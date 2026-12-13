//! The device lives on its own thread: it finds the NanoVNA, runs what the UI asks for,
//! and notices when it is unplugged. The UI never blocks on USB.

use eframe::egui;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use vna_core::{device, DeviceInfo, Point, Screen};

pub enum Cmd {
    /// One sweep; `resume` lets the device's own sweep carry on afterwards.
    Sweep {
        start_hz: u32,
        stop_hz: u32,
        points: u16,
        resume: bool,
    },
    Resume,
    Capture,
}

pub enum Event {
    Connected(DeviceInfo),
    Disconnected(String),
    Sweep { points: Vec<Point>, ms: u128 },
    Screen(Screen),
    Battery(u32),
    Error(String),
}

pub fn spawn(cmds: Receiver<Cmd>, events: Sender<Event>, ctx: egui::Context) {
    std::thread::Builder::new()
        .name("nanovna".into())
        .spawn(move || run(cmds, events, ctx))
        .expect("start the device thread");
}

fn run(cmds: Receiver<Cmd>, events: Sender<Event>, ctx: egui::Context) {
    let send = |e: Event| {
        let _ = events.send(e);
        ctx.request_repaint();
    };
    loop {
        // Not connected: look for a NanoVNA once a second
        let Some(port) = device::find_port() else {
            if wait_or_quit(&cmds, Duration::from_secs(1)) {
                return;
            }
            continue;
        };
        let (mut vna, info) = match device::open(&port) {
            Ok(v) => v,
            Err(e) => {
                send(Event::Error(format!("{e:#}")));
                if wait_or_quit(&cmds, Duration::from_secs(3)) {
                    return;
                }
                continue;
            }
        };
        send(Event::Connected(info.clone()));
        let mut next_battery = Instant::now();

        // Connected: run commands until something fails or the port goes away
        let reason = loop {
            if Instant::now() >= next_battery {
                match vna.battery_mv() {
                    Ok(mv) => send(Event::Battery(mv)),
                    Err(e) => break format!("{e:#}"),
                }
                next_battery = Instant::now() + Duration::from_secs(15);
            }
            let cmd = match cmds.recv_timeout(Duration::from_millis(500)) {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => {
                    if device::find_port().as_deref() != Some(port.as_str()) {
                        break "unplugged".into();
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = vna.resume();
                    return;
                }
            };
            let r = match cmd {
                Cmd::Sweep {
                    start_hz,
                    stop_hz,
                    points,
                    resume,
                } => {
                    let t = Instant::now();
                    vna.scan_s11(start_hz, stop_hz, points).and_then(|p| {
                        let ms = t.elapsed().as_millis();
                        if resume {
                            vna.resume()?;
                        }
                        send(Event::Sweep { points: p, ms });
                        Ok(())
                    })
                }
                Cmd::Resume => vna.resume(),
                Cmd::Capture => vna
                    .capture(info.lcd.0, info.lcd.1)
                    .map(|s| send(Event::Screen(s))),
            };
            if let Err(e) = r {
                // A refusal (bad range, too many points) leaves the link fine; anything else drops it
                let msg = format!("{e:#}");
                if msg.contains("refused") || msg.contains("bad sweep") {
                    send(Event::Error(msg));
                } else {
                    break msg;
                }
            }
        };
        send(Event::Disconnected(reason));
        if wait_or_quit(&cmds, Duration::from_secs(1)) {
            return;
        }
    }
}

/// Sleep, dropping commands meant for a device that isn't there. True if the UI has gone.
fn wait_or_quit(cmds: &Receiver<Cmd>, d: Duration) -> bool {
    let end = Instant::now() + d;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        match cmds.recv_timeout(left) {
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => return true,
        }
    }
}
