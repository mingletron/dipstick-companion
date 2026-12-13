//! DipStick Companion: a desktop window onto a NanoVNA running DipStick.

// Release builds on Windows: no console window next to the app (debug builds keep it, for logs)
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod worker;

use eframe::egui::{self, Color32, RichText};
use egui_plot::{HLine, Legend, Line, Plot, PlotPoints, Points, VLine};
use std::sync::mpsc::{channel, Receiver, Sender};
use vna_core::{bands::BANDS, rf, touchstone, trim, DeviceInfo, Point, Screen};
use worker::{Cmd, Event};

const Z0: f64 = 50.0;
const SWR_TOP: f64 = 10.0;
const ORANGE: Color32 = Color32::from_rgb(240, 150, 40);
const BLUE: Color32 = Color32::from_rgb(90, 160, 240);
const GREEN: Color32 = Color32::from_rgb(80, 200, 120);

fn main() -> eframe::Result {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("dipstick_companion=info"),
    )
    .init();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "DipStick Companion",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

#[derive(PartialEq, Clone, Copy)]
enum View {
    Swr,
    Smith,
    Rx,
    ReturnLoss,
}

struct App {
    cmds: Sender<Cmd>,
    events: Receiver<Event>,
    device: Option<DeviceInfo>,
    battery_mv: Option<u32>,
    status: String,
    start_mhz: String,
    stop_mhz: String,
    points: u16,
    band: Option<usize>,
    live: bool,
    busy: bool,
    sweep: Vec<Point>,
    sweep_ms: u128,
    marker: Option<usize>,
    view: View,
    screen: Option<(Screen, egui::TextureHandle)>,
    /// A frozen sweep, drawn faded behind the live one for before/after comparison.
    reference: Option<Vec<Point>>,
    target_mhz: String,
    /// Element length now, in whatever unit the user likes; optional.
    length_now: String,
    /// Trim from the marker instead of the lowest SWR.
    dip_from_marker: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let (cmd_tx, cmd_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        worker::spawn(cmd_rx, ev_tx, cc.egui_ctx.clone());
        let (lo, hi) = BANDS[5].view(); // 20m
        App {
            cmds: cmd_tx,
            events: ev_rx,
            device: None,
            battery_mv: None,
            status: "Looking for a NanoVNA on USB…".into(),
            start_mhz: mhz(lo),
            stop_mhz: mhz(hi),
            points: 101,
            band: Some(5),
            live: false,
            busy: false,
            sweep: vec![],
            sweep_ms: 0,
            marker: None,
            view: View::Swr,
            screen: None,
            reference: None,
            target_mhz: mhz(band_centre(5)),
            length_now: String::new(),
            dip_from_marker: false,
        }
    }

    fn handle(&mut self, ctx: &egui::Context, e: Event) {
        log::debug!(
            "event: {}",
            match &e {
                Event::Connected(i) => format!("connected {i:?}"),
                Event::Disconnected(w) => format!("disconnected: {w}"),
                Event::Sweep { points, ms } => format!("sweep {} points in {ms} ms", points.len()),
                Event::Screen(s) => format!("screen {}x{}", s.width, s.height),
                Event::Battery(mv) => format!("battery {mv} mV"),
                Event::Error(m) => format!("error: {m}"),
            }
        );
        match e {
            Event::Connected(info) => {
                self.status = format!("Connected: {} on {}", info.board, info.port);
                self.points = self.points.min(info.max_points);
                self.device = Some(info);
            }
            Event::Disconnected(why) => {
                self.status = format!("Disconnected ({why}). Looking for it again…");
                self.device = None;
                self.battery_mv = None;
                self.busy = false;
                self.live = false;
            }
            Event::Sweep { points, ms } => {
                self.busy = false;
                self.sweep_ms = ms;
                // keep the marker on the same frequency, not the same point number,
                // so it stays put when the range or point count changes
                // (one outside the new range goes to the best SWR instead)
                let inside = |f: &u32| {
                    points
                        .first()
                        .zip(points.last())
                        .is_some_and(|(a, b)| (a.freq_hz..=b.freq_hz).contains(f))
                };
                let at = self
                    .marker
                    .and_then(|m| self.sweep.get(m))
                    .map(|p| p.freq_hz)
                    .filter(inside);
                self.marker = match at {
                    Some(f) => rf::nearest_index(&points, f),
                    None => rf::best_index(&points),
                };
                self.sweep = points;
                if self.live {
                    self.request_sweep();
                }
            }
            Event::Screen(s) => {
                self.busy = false;
                let shown = if self.device.as_ref().is_some_and(|d| d.portrait) {
                    s.rotated_cw()
                } else {
                    s
                };
                let tex = ctx.load_texture(
                    "screen",
                    egui::ColorImage::from_rgb([shown.width, shown.height], &shown.rgb),
                    Default::default(),
                );
                self.screen = Some((shown, tex));
            }
            Event::Battery(mv) => self.battery_mv = Some(mv),
            Event::Error(msg) => {
                self.busy = false;
                self.live = false;
                self.status = msg;
            }
        }
    }

    fn range_hz(&self) -> Option<(u32, u32)> {
        let p = |s: &str| {
            s.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| *v > 0.0)
                .map(|v| (v * 1e6).round() as u32)
        };
        let (a, b) = (p(&self.start_mhz)?, p(&self.stop_mhz)?);
        (b > a).then_some((a, b))
    }

    fn request_sweep(&mut self) {
        let Some((start_hz, stop_hz)) = self.range_hz() else {
            self.status = "Start and stop must be numbers in MHz, start below stop.".into();
            self.live = false;
            return;
        };
        log::debug!(
            "sweep requested: {start_hz}-{stop_hz} Hz, {} points, live {}",
            self.points,
            self.live
        );
        if self
            .cmds
            .send(Cmd::Sweep {
                start_hz,
                stop_hz,
                points: self.points,
                resume: !self.live,
            })
            .is_ok()
        {
            self.busy = true;
        }
    }

    fn export_s1p(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Touchstone", &["s1p"])
            .set_file_name("sweep.s1p")
            .save_file()
        else {
            return;
        };
        let who = self
            .device
            .as_ref()
            .map(|d| format!("{} {}", d.board, d.firmware))
            .unwrap_or_default();
        let text = touchstone::s1p(&self.sweep, &format!("DipStick Companion\n{who}"));
        self.status = match std::fs::write(&path, text) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("Couldn't save: {e}"),
        };
    }

    fn save_png(&mut self) {
        let Some((s, _)) = &self.screen else { return };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("nanovna.png")
            .save_file()
        else {
            return;
        };
        let r = (|| -> anyhow::Result<()> {
            let mut enc = png::Encoder::new(
                std::io::BufWriter::new(std::fs::File::create(&path)?),
                s.width as u32,
                s.height as u32,
            );
            enc.set_color(png::ColorType::Rgb);
            enc.write_header()?.write_image_data(&s.rgb)?;
            Ok(())
        })();
        self.status = match r {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("Couldn't save: {e}"),
        };
    }
}

impl App {
    fn reference_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Reference");
        ui.horizontal(|ui| {
            if ui
                .button("Freeze this sweep")
                .on_hover_text("Keep this sweep on the charts, faded, to compare later sweeps with")
                .clicked()
            {
                self.reference = Some(self.sweep.clone());
            }
            if ui
                .add_enabled(self.reference.is_some(), egui::Button::new("Clear"))
                .clicked()
            {
                self.reference = None;
            }
        });
        let Some(reference) = &self.reference else {
            ui.label(
                RichText::new(
                    "Freeze a sweep before you trim, then sweep again to see what moved.",
                )
                .small()
                .weak(),
            );
            return;
        };
        if let (Some(was), Some(now)) = (trim::best_dip(reference), trim::best_dip(&self.sweep)) {
            egui::Grid::new("vsref").num_columns(2).show(ui, |ui| {
                ui.label("Dip");
                ui.label(format!(
                    "{:.3} → {:.3} MHz",
                    was.freq_hz / 1e6,
                    now.freq_hz / 1e6
                ));
                ui.end_row();
                ui.label("Moved");
                ui.label(format!("{:+.3} MHz", (now.freq_hz - was.freq_hz) / 1e6));
                ui.end_row();
                ui.label("Best SWR");
                let better = now.swr < was.swr;
                ui.label(format!("{} → {}", fmt_swr(was.swr), fmt_swr(now.swr)));
                ui.end_row();
                ui.label("");
                if (now.swr - was.swr).abs() < 0.01 {
                    ui.label(RichText::new("about the same").weak());
                } else if better {
                    ui.colored_label(GREEN, "better");
                } else {
                    ui.colored_label(ORANGE, "worse");
                }
                ui.end_row();
            });
        }
    }

    fn trim_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Trim");
        egui::Grid::new("trim").num_columns(2).show(ui, |ui| {
            ui.label("Target MHz");
            ui.add(egui::TextEdit::singleline(&mut self.target_mhz).desired_width(110.0));
            ui.end_row();
            ui.label("Dip at");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.dip_from_marker, false, "Best SWR");
                ui.selectable_value(&mut self.dip_from_marker, true, "Marker");
            });
            ui.end_row();
            ui.label("Length now");
            ui.add(
                egui::TextEdit::singleline(&mut self.length_now)
                    .hint_text("optional")
                    .desired_width(110.0),
            );
            ui.end_row();
        });
        let dip = if self.dip_from_marker {
            self.marker
                .and_then(|i| self.sweep.get(i))
                .map(|p| trim::Dip {
                    freq_hz: p.freq_hz as f64,
                    swr: p.s11.swr(),
                    at_edge: false,
                })
        } else {
            trim::best_dip(&self.sweep)
        };
        let (Some(dip), Some(target)) = (dip, parse_pos(&self.target_mhz)) else {
            ui.label(RichText::new("Enter a target frequency in MHz.").weak());
            return;
        };
        let a = trim::Advice::new(dip, target * 1e6);
        let pct = a.change.abs() * 100.0;
        if a.on_target() {
            ui.label(RichText::new("ON TARGET").strong().size(20.0).color(GREEN));
        } else if a.change < 0.0 {
            ui.label(
                RichText::new(format!("SHORTEN {pct:.1}%"))
                    .strong()
                    .size(20.0)
                    .color(ORANGE),
            );
        } else {
            ui.label(
                RichText::new(format!("LENGTHEN {pct:.1}%"))
                    .strong()
                    .size(20.0)
                    .color(BLUE),
            );
        }
        ui.label(format!(
            "Dip {:.3} MHz is {:.3} MHz {} the target",
            dip.freq_hz / 1e6,
            a.offset_hz().abs() / 1e6,
            if a.offset_hz() < 0.0 {
                "below"
            } else {
                "above"
            }
        ));
        if let Some(now) = parse_pos(&self.length_now).filter(|_| !a.on_target()) {
            let new = a.new_length(now);
            ui.label(
                RichText::new(if new < now {
                    format!("Cut to {new:.1} (take off {:.1})", now - new)
                } else {
                    format!("Extend to {new:.1} (add {:.1})", new - now)
                })
                .strong(),
            );
        }
        if dip.at_edge {
            ui.colored_label(
                ORANGE,
                "The dip is at the edge of the sweep: widen it to find the real one.",
            );
        }
        let res = trim::resonances(&self.sweep, Z0);
        match res.iter().filter(|r| r.series).min_by(|x, y| {
            (x.freq_hz - a.target_hz)
                .abs()
                .total_cmp(&(y.freq_hz - a.target_hz).abs())
        }) {
            Some(r) => ui.label(format!(
                "X = 0 at {:.3} MHz, R {:.0} Ω",
                r.freq_hz / 1e6,
                r.r_ohms
            )),
            None => ui.label(RichText::new("No series resonance (X = 0) in this sweep").weak()),
        };
        ui.label(
            RichText::new(
                "Length scales by dip ÷ target. For a dipole, take half off each leg; \
                 with traps or loading coils, trim in small steps and sweep again.",
            )
            .small()
            .weak(),
        );
    }
}

fn band_centre(i: usize) -> u32 {
    let b = &BANDS[i];
    b.lo_hz + (b.hi_hz - b.lo_hz) / 2
}

fn parse_pos(s: &str) -> Option<f64> {
    s.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
}

fn mhz(hz: u32) -> String {
    let s = format!("{:.6}", hz as f64 / 1e6);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn fmt_swr(s: f64) -> String {
    if s.is_finite() && s < 100.0 {
        format!("{s:.2}")
    } else {
        "∞".into()
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while let Ok(e) = self.events.try_recv() {
            self.handle(&ctx, e);
        }
        let connected = self.device.is_some();

        egui::Panel::top("bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("DipStick Companion").strong());
                ui.separator();
                match &self.device {
                    Some(d) => {
                        ui.colored_label(Color32::from_rgb(80, 200, 120), "●");
                        ui.label(format!("{} · {}", d.board, d.firmware));
                    }
                    None => {
                        ui.colored_label(Color32::GRAY, "●");
                        ui.label("Not connected");
                    }
                }
                if let Some(mv) = self.battery_mv {
                    ui.separator();
                    ui.label(format!("Battery {:.2} V", mv as f64 / 1000.0));
                }
            });
        });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status);
                if !self.sweep.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(format!(
                            "{} points in {} ms",
                            self.sweep.len(),
                            self.sweep_ms
                        ));
                    });
                }
            });
        });

        egui::Panel::left("controls")
            .resizable(false)
            .exact_size(250.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(6.0);
                    ui.heading("Sweep");
                    egui::ComboBox::from_label("Band")
                        .selected_text(self.band.map_or("Custom", |b| BANDS[b].name))
                        .show_ui(ui, |ui| {
                            for (i, b) in BANDS.iter().enumerate() {
                                if ui.selectable_label(self.band == Some(i), b.name).clicked() {
                                    self.band = Some(i);
                                    let (lo, hi) = b.view();
                                    self.start_mhz = mhz(lo);
                                    self.stop_mhz = mhz(hi);
                                    self.target_mhz = mhz(band_centre(i));
                                }
                            }
                        });
                    egui::Grid::new("range").num_columns(2).show(ui, |ui| {
                        ui.label("Start MHz");
                        if ui.text_edit_singleline(&mut self.start_mhz).changed() {
                            self.band = None;
                        }
                        ui.end_row();
                        ui.label("Stop MHz");
                        if ui.text_edit_singleline(&mut self.stop_mhz).changed() {
                            self.band = None;
                        }
                        ui.end_row();
                        ui.label("Points");
                        let max = self.device.as_ref().map_or(201, |d| d.max_points);
                        egui::ComboBox::from_id_salt("pts")
                            .selected_text(self.points.to_string())
                            .show_ui(ui, |ui| {
                                for p in [51u16, 101, 201, 401].into_iter().filter(|&p| p <= max) {
                                    ui.selectable_value(&mut self.points, p, p.to_string());
                                }
                            });
                        ui.end_row();
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                connected && !self.busy && !self.live,
                                egui::Button::new("Sweep"),
                            )
                            .clicked()
                        {
                            self.request_sweep();
                        }
                        let was = self.live;
                        ui.add_enabled(connected, egui::Checkbox::new(&mut self.live, "Live"));
                        if self.live && !was && !self.busy {
                            self.request_sweep();
                        }
                        if !self.live && was {
                            let _ = self.cmds.send(Cmd::Resume);
                        }
                    });
                    ui.label(
                        RichText::new(
                            "Sweeps use the calibration DipStick has loaded for the band it's on.",
                        )
                        .small()
                        .weak(),
                    );

                    ui.separator();
                    ui.heading("Reading");
                    if let Some(i) = self.marker.filter(|&i| i < self.sweep.len()) {
                        let p = self.sweep[i];
                        let (r, x) = p.s11.impedance(Z0);
                        egui::Grid::new("marker").num_columns(2).show(ui, |ui| {
                            ui.label("Marker");
                            ui.label(format!("{} MHz", mhz(p.freq_hz)));
                            ui.end_row();
                            ui.label("SWR");
                            ui.label(RichText::new(fmt_swr(p.s11.swr())).strong().size(18.0));
                            ui.end_row();
                            ui.label("Z");
                            ui.label(format!(
                                "{r:.1} {} j{:.1} Ω",
                                if x < 0.0 { "−" } else { "+" },
                                x.abs()
                            ));
                            ui.end_row();
                            ui.label("Return loss");
                            ui.label(format!("{:.1} dB", p.s11.return_loss_db()));
                            ui.end_row();
                        });
                        let mut m = i;
                        if ui
                            .add(
                                egui::Slider::new(&mut m, 0..=self.sweep.len() - 1)
                                    .show_value(false),
                            )
                            .changed()
                        {
                            self.marker = Some(m);
                        }
                        if let Some(b) = rf::best(&self.sweep) {
                            ui.label(format!(
                                "Best SWR {} at {} MHz",
                                fmt_swr(b.s11.swr()),
                                mhz(b.freq_hz)
                            ));
                        }
                        match rf::bandwidth(&self.sweep, 2.0) {
                            Some((lo, hi)) => ui.label(format!(
                                "2:1 from {:.3} to {:.3} MHz ({:.0} kHz)",
                                lo / 1e6,
                                hi / 1e6,
                                (hi - lo) / 1e3
                            )),
                            None => ui.label("Nowhere below 2:1"),
                        };
                        if ui.button("Marker to best SWR").clicked() {
                            self.marker = rf::best_index(&self.sweep);
                        }
                    } else {
                        ui.label(RichText::new("No sweep yet.").weak());
                    }

                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!self.sweep.is_empty(), egui::Button::new("Export .s1p…"))
                            .clicked()
                        {
                            self.export_s1p();
                        }
                        if ui
                            .add_enabled(
                                connected && !self.busy && !self.live,
                                egui::Button::new("Screenshot"),
                            )
                            .clicked()
                            && self.cmds.send(Cmd::Capture).is_ok()
                        {
                            self.busy = true;
                        }
                    });

                    if !self.sweep.is_empty() {
                        ui.separator();
                        self.reference_ui(ui);
                        ui.separator();
                        self.trim_ui(ui);
                    }
                });
            });

        let mut close_screen = false;
        if let Some((s, tex)) = &self.screen {
            let mut open = true;
            let mut save = false;
            egui::Window::new("Screen")
                .open(&mut open)
                .resizable(false)
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, 70.0))
                .show(&ctx, |ui| {
                    ui.add(
                        egui::Image::new(tex)
                            .fit_to_exact_size(egui::vec2(s.width as f32, s.height as f32)),
                    );
                    save = ui.button("Save PNG…").clicked();
                });
            if save {
                self.save_png();
            }
            close_screen = !open;
        }
        if close_screen {
            self.screen = None;
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.view, View::Swr, "SWR");
                ui.selectable_value(&mut self.view, View::Smith, "Smith");
                ui.selectable_value(&mut self.view, View::Rx, "R + jX");
                ui.selectable_value(&mut self.view, View::ReturnLoss, "Return loss");
            });
            let overlay = charts::Overlay {
                reference: self.reference.as_deref(),
                target_mhz: parse_pos(&self.target_mhz),
            };
            if let Some(i) = charts::show(ui, self.view, &self.sweep, self.marker, &overlay) {
                self.marker = Some(i);
            }
        });
    }
}

mod charts {
    use super::*;

    /// What's drawn over the sweep besides the marker.
    pub struct Overlay<'a> {
        pub reference: Option<&'a [Point]>,
        pub target_mhz: Option<f64>,
    }

    const FADED: Color32 = Color32::from_gray(140);

    /// Draws the chosen chart; returns a new marker index if the user clicked or dragged on it.
    pub fn show(
        ui: &mut egui::Ui,
        view: View,
        sweep: &[Point],
        marker: Option<usize>,
        overlay: &Overlay,
    ) -> Option<usize> {
        if view == View::Smith {
            return smith(ui, sweep, marker, overlay.reference);
        }
        let f = |p: &Point| p.freq_hz as f64 / 1e6;
        let series = |g: &dyn Fn(&Point) -> f64| -> PlotPoints {
            sweep.iter().map(|p| [f(p), g(p)]).collect()
        };
        let faded = |name: &str, g: &dyn Fn(&Point) -> f64| -> Option<Line> {
            let r = overlay.reference?;
            let pts: PlotPoints = r.iter().map(|p| [f(p), g(p)]).collect();
            Some(Line::new(name, pts).color(FADED).width(1.5))
        };
        let swr = |p: &Point| p.s11.swr().min(SWR_TOP);
        let r_of = |p: &Point| p.s11.impedance(Z0).0.clamp(-2000.0, 2000.0);
        let x_of = |p: &Point| p.s11.impedance(Z0).1.clamp(-2000.0, 2000.0);
        let rl = |p: &Point| -p.s11.return_loss_db().min(60.0);
        let marker_f = marker.and_then(|i| sweep.get(i)).map(f);
        let plot = Plot::new(("chart", view as u8))
            .x_axis_label("MHz")
            .legend(Legend::default())
            .allow_double_click_reset(true);
        let plot = match view {
            View::Swr => plot.include_y(1.0).include_y(3.0).y_axis_label("SWR"),
            View::Rx => plot.y_axis_label("Ω"),
            _ => plot.include_y(0.0).y_axis_label("dB"),
        };
        let resp = plot.show(ui, |pu| {
            let refs = match view {
                View::Swr => vec![faded("Reference", &swr)],
                View::Rx => vec![faded("Reference R", &r_of), faded("Reference X", &x_of)],
                _ => vec![faded("Reference", &rl)],
            };
            for line in refs.into_iter().flatten() {
                pu.line(line);
            }
            // only inside the sweep: a typo'd target mustn't stretch the axis to it
            let in_sweep = |t: f64| {
                sweep
                    .first()
                    .zip(sweep.last())
                    .is_some_and(|(a, b)| (f(a)..=f(b)).contains(&t))
            };
            if let Some(t) = overlay.target_mhz.filter(|&t| in_sweep(t)) {
                pu.vline(
                    VLine::new("Target", t)
                        .color(GREEN)
                        .style(egui_plot::LineStyle::dashed_dense()),
                );
            }
            match view {
                View::Swr => {
                    pu.hline(
                        HLine::new("2:1", 2.0)
                            .color(Color32::from_rgb(200, 160, 40))
                            .style(egui_plot::LineStyle::dashed_loose()),
                    );
                    pu.line(Line::new("SWR", series(&swr)).width(2.0));
                }
                View::Rx => {
                    pu.line(Line::new("R", series(&r_of)).width(2.0));
                    pu.line(Line::new("X", series(&x_of)).width(2.0));
                }
                _ => pu.line(Line::new("Return loss", series(&rl)).width(2.0)),
            }
            if let Some(x) = marker_f {
                pu.vline(VLine::new("Marker", x).color(Color32::from_rgb(230, 80, 80)));
            }
            pu.pointer_coordinate()
        });
        let r = &resp.response;
        if (r.clicked() || r.dragged()) && !sweep.is_empty() {
            let x = resp.inner?.x;
            return (0..sweep.len()).min_by(|&a, &b| {
                (f(&sweep[a]) - x)
                    .abs()
                    .total_cmp(&(f(&sweep[b]) - x).abs())
            });
        }
        None
    }

    fn smith(
        ui: &mut egui::Ui,
        sweep: &[Point],
        marker: Option<usize>,
        reference: Option<&[Point]>,
    ) -> Option<usize> {
        let grid = Color32::from_gray(90);
        let circle = |cx: f64, cy: f64, r: f64| -> Vec<[f64; 2]> {
            (0..=180)
                .map(|i| {
                    let a = i as f64 / 180.0 * std::f64::consts::TAU;
                    [cx + r * a.cos(), cy + r * a.sin()]
                })
                .collect()
        };
        let inside = |pts: Vec<[f64; 2]>| -> Vec<Vec<[f64; 2]>> {
            // split an arc into the runs that lie inside the unit circle
            let mut runs = vec![vec![]];
            for p in pts {
                if p[0].hypot(p[1]) <= 1.0001 {
                    runs.last_mut().unwrap().push(p);
                } else if !runs.last().unwrap().is_empty() {
                    runs.push(vec![]);
                }
            }
            runs.into_iter().filter(|r| r.len() > 1).collect()
        };
        let resp = Plot::new("smith")
            .data_aspect(1.0)
            .show_axes(false)
            .show_grid(false)
            .include_x(-1.1)
            .include_x(1.1)
            .include_y(-1.1)
            .include_y(1.1)
            .allow_double_click_reset(true)
            .legend(Legend::default())
            .show(ui, |pu| {
                pu.line(Line::new("", circle(0.0, 0.0, 1.0)).color(Color32::from_gray(150)));
                pu.line(Line::new("", vec![[-1.0, 0.0], [1.0, 0.0]]).color(grid));
                for r in [0.2, 0.5, 1.0, 2.0, 5.0] {
                    pu.line(Line::new("", circle(r / (1.0 + r), 0.0, 1.0 / (1.0 + r))).color(grid));
                }
                for x in [0.2f64, 0.5, 1.0, 2.0, 5.0] {
                    for s in [1.0, -1.0] {
                        for run in inside(circle(1.0, s / x, 1.0 / x)) {
                            pu.line(Line::new("", run).color(grid));
                        }
                    }
                }
                pu.line(
                    Line::new("2:1", circle(0.0, 0.0, 1.0 / 3.0))
                        .color(Color32::from_rgb(200, 160, 40))
                        .style(egui_plot::LineStyle::dashed_loose()),
                );
                if let Some(r) = reference {
                    let trace: PlotPoints = r.iter().map(|p| [p.s11.re, p.s11.im]).collect();
                    pu.line(Line::new("Reference", trace).color(FADED).width(1.5));
                }
                let trace: PlotPoints = sweep.iter().map(|p| [p.s11.re, p.s11.im]).collect();
                pu.line(Line::new("S11", trace).width(2.0));
                if let Some(p) = marker.and_then(|i| sweep.get(i)) {
                    pu.points(
                        Points::new("Marker", vec![[p.s11.re, p.s11.im]])
                            .radius(5.0)
                            .color(Color32::from_rgb(230, 80, 80)),
                    );
                }
                pu.pointer_coordinate()
            });
        let r = &resp.response;
        if (r.clicked() || r.dragged()) && !sweep.is_empty() {
            let c = resp.inner?;
            return (0..sweep.len()).min_by(|&a, &b| {
                let d = |i: usize| (sweep[i].s11.re - c.x).hypot(sweep[i].s11.im - c.y);
                d(a).total_cmp(&d(b))
            });
        }
        None
    }
}
