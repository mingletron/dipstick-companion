//! The firmware's shell: `command\r` in, the command echoed back, its output, then `ch> `.
//! A few commands (`scan_bin`, `capture`) send binary data between the echo and the prompt.

use crate::rf::{Gamma, Point};
use anyhow::{bail, Context, Result};
use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant};

pub const PROMPT: &[u8] = b"ch> ";
const TEXT_TIMEOUT: Duration = Duration::from_secs(5);
const DATA_TIMEOUT: Duration = Duration::from_secs(20);

/// `scan` output mask bits (main.c, SCAN_MASK_*)
const MASK_FREQ: u16 = 1 << 0;
const MASK_S11: u16 = 1 << 1;

/// A screenshot: big-endian RGB565 as the panel sends it, converted to RGB8.
#[derive(Clone)]
pub struct Screen {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

impl Screen {
    /// A quarter turn clockwise (DipStick draws in portrait; `capture` reads the panel in landscape).
    pub fn rotated_cw(&self) -> Screen {
        let (w, h) = (self.width, self.height);
        let mut rgb = vec![0u8; self.rgb.len()];
        for y in 0..h {
            for x in 0..w {
                let (nx, ny) = (h - 1 - y, x); // new image is h wide, w high
                let src = (y * w + x) * 3;
                let dst = (ny * h + nx) * 3;
                rgb[dst..dst + 3].copy_from_slice(&self.rgb[src..src + 3]);
            }
        }
        Screen {
            width: h,
            height: w,
            rgb,
        }
    }
}

pub struct Console<P: Read + Write> {
    port: P,
    pending: Vec<u8>, // bytes read past the end of the last thing we waited for
}

impl<P: Read + Write> Console<P> {
    pub fn new(port: P) -> Self {
        Console {
            port,
            pending: Vec::new(),
        }
    }

    /// Get to a clean prompt: end any half-typed line and drop whatever was waiting.
    pub fn sync(&mut self) -> Result<()> {
        self.port.write_all(b"\r")?;
        self.read_until(PROMPT, Duration::from_secs(2))
            .context("no prompt from the device")?;
        self.pending.clear();
        Ok(())
    }

    fn fill(&mut self, deadline: Instant) -> Result<()> {
        let mut buf = [0u8; 4096];
        loop {
            if Instant::now() > deadline {
                bail!("the device stopped answering");
            }
            match self.port.read(&mut buf) {
                Ok(0) => bail!("the device went away"),
                Ok(n) => {
                    self.pending.extend_from_slice(&buf[..n]);
                    return Ok(());
                }
                Err(e) if e.kind() == ErrorKind::TimedOut || e.kind() == ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn read_until(&mut self, end: &[u8], limit: Duration) -> Result<Vec<u8>> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(i) = find(&self.pending, end) {
                let rest = self.pending.split_off(i + end.len());
                return Ok(std::mem::replace(&mut self.pending, rest));
            }
            self.fill(deadline)?;
        }
    }

    fn read_exact(&mut self, n: usize, limit: Duration) -> Result<Vec<u8>> {
        let deadline = Instant::now() + limit;
        while self.pending.len() < n {
            self.fill(deadline)?;
        }
        let rest = self.pending.split_off(n);
        Ok(std::mem::replace(&mut self.pending, rest))
    }

    fn send(&mut self, cmd: &str) -> Result<()> {
        self.port.write_all(cmd.as_bytes())?;
        self.port.write_all(b"\r")?;
        self.port.flush()?;
        // The shell echoes the line back first
        self.read_until(b"\r\n", TEXT_TIMEOUT)
            .with_context(|| format!("no echo for `{cmd}`"))?;
        Ok(())
    }

    /// Run a text command and return its output, without the echo and the prompt.
    pub fn text(&mut self, cmd: &str) -> Result<String> {
        self.send(cmd)?;
        let out = self.read_until(PROMPT, TEXT_TIMEOUT)?;
        let s = String::from_utf8_lossy(&out[..out.len() - PROMPT.len()]).replace('\r', "");
        Ok(s.trim_end().to_string())
    }

    /// One S11 sweep. Pauses the device's own sweep: call [`Console::resume`] when done.
    pub fn scan_s11(&mut self, start_hz: u32, stop_hz: u32, points: u16) -> Result<Vec<Point>> {
        if stop_hz <= start_hz || points < 2 {
            bail!("bad sweep: {start_hz}-{stop_hz} Hz, {points} points");
        }
        self.send(&format!(
            "scan_bin {start_hz} {stop_hz} {points} {}",
            MASK_FREQ | MASK_S11
        ))?;
        let hdr = self.read_exact(4, DATA_TIMEOUT)?;
        // A refusal ("sweep points exceeds range 201") comes back as text instead
        if hdr[0] & 0x80 == 0 {
            let more = self.read_until(PROMPT, TEXT_TIMEOUT)?;
            let msg = String::from_utf8_lossy(&[hdr, more].concat()).replace("ch> ", "");
            bail!("the device refused the sweep: {}", msg.trim());
        }
        let mask = u16::from_le_bytes([hdr[0], hdr[1]]);
        let n = u16::from_le_bytes([hdr[2], hdr[3]]) as usize;
        if mask & (MASK_FREQ | MASK_S11) != MASK_FREQ | MASK_S11 {
            bail!("unexpected scan mask {mask:#x}");
        }
        let data = self.read_exact(n * 12, DATA_TIMEOUT)?;
        self.read_until(PROMPT, TEXT_TIMEOUT)?;
        Ok(data
            .as_chunks::<12>()
            .0
            .iter()
            .map(|c| Point {
                freq_hz: u32::from_le_bytes(c[0..4].try_into().unwrap()),
                s11: Gamma {
                    re: f32::from_le_bytes(c[4..8].try_into().unwrap()) as f64,
                    im: f32::from_le_bytes(c[8..12].try_into().unwrap()) as f64,
                },
            })
            .collect())
    }

    /// Let the device carry on with its own sweep.
    pub fn resume(&mut self) -> Result<()> {
        self.text("resume").map(|_| ())
    }

    /// Battery voltage in millivolts.
    pub fn battery_mv(&mut self) -> Result<u32> {
        let s = self.text("vbat")?;
        s.split_whitespace()
            .next()
            .and_then(|v| v.parse().ok())
            .with_context(|| format!("odd vbat reply: {s}"))
    }

    /// The panel as it is now, `width` x `height` as the device reports it (`info`: `Lcd:480x320`).
    pub fn capture(&mut self, width: usize, height: usize) -> Result<Screen> {
        self.send("capture")?;
        let raw = self.read_exact(width * height * 2, DATA_TIMEOUT)?;
        self.read_until(PROMPT, TEXT_TIMEOUT)?;
        let rgb = raw
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| {
                let v = u16::from_be_bytes([p[0], p[1]]);
                let (r, g, b) = ((v >> 11) & 31, (v >> 5) & 63, v & 31);
                [
                    (r << 3 | r >> 2) as u8,
                    (g << 2 | g >> 4) as u8,
                    (b << 3 | b >> 2) as u8,
                ]
            })
            .collect();
        Ok(Screen { width, height, rgb })
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// A fake device: replies are queued per command, handed out a few bytes at a time.
    pub struct Fake {
        pub written: Vec<u8>,
        replies: VecDeque<Vec<u8>>,
        out: VecDeque<u8>,
    }

    impl Fake {
        pub fn new(replies: Vec<Vec<u8>>) -> Self {
            Fake {
                written: vec![],
                replies: replies.into(),
                out: VecDeque::new(),
            }
        }
    }
    impl Write for Fake {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.written.extend_from_slice(b);
            if b.ends_with(b"\r") {
                if let Some(r) = self.replies.pop_front() {
                    self.out.extend(r);
                }
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.out.is_empty() {
                return Err(ErrorKind::TimedOut.into());
            }
            let n = buf.len().min(7).min(self.out.len()); // small reads, like USB packets split up
            for b in buf.iter_mut().take(n) {
                *b = self.out.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    fn reply(echo: &str, body: &[u8]) -> Vec<u8> {
        [format!("{echo}\r\n").as_bytes(), body, PROMPT].concat()
    }

    #[test]
    fn text_strips_echo_and_prompt() {
        let mut c = Console::new(Fake::new(vec![reply("version", b"1.2.52\r\n")]));
        assert_eq!(c.text("version").unwrap(), "1.2.52");
    }

    #[test]
    fn battery() {
        let mut c = Console::new(Fake::new(vec![reply("vbat", b"4072 mV\r\n")]));
        assert_eq!(c.battery_mv().unwrap(), 4072);
    }

    #[test]
    fn scan_binary() {
        let mut body = vec![];
        body.extend_from_slice(&(0x83u16).to_le_bytes());
        body.extend_from_slice(&2u16.to_le_bytes());
        for (f, re, im) in [(14_000_000u32, 0.5f32, -0.25f32), (14_350_000, 0.0, 0.0)] {
            body.extend_from_slice(&f.to_le_bytes());
            body.extend_from_slice(&re.to_le_bytes());
            body.extend_from_slice(&im.to_le_bytes());
        }
        let mut c = Console::new(Fake::new(vec![reply(
            "scan_bin 14000000 14350000 2 3",
            &body,
        )]));
        let p = c.scan_s11(14_000_000, 14_350_000, 2).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].freq_hz, 14_000_000);
        assert_eq!((p[0].s11.re, p[0].s11.im), (0.5, -0.25));
        assert_eq!(c.port.written, b"scan_bin 14000000 14350000 2 3\r");
    }

    #[test]
    fn scan_refused() {
        let mut c = Console::new(Fake::new(vec![reply(
            "scan_bin 1 2 999 3",
            b"sweep points exceeds range 201\r\n",
        )]));
        let e = c.scan_s11(1, 2, 999).unwrap_err().to_string();
        assert!(e.contains("exceeds range 201"), "{e}");
    }

    #[test]
    fn capture_and_rotate() {
        // 2x1: red, then blue
        let px = [0xF8u8, 0x00, 0x00, 0x1F];
        let mut c = Console::new(Fake::new(vec![reply("capture", &px)]));
        let s = c.capture(2, 1).unwrap();
        assert_eq!(s.rgb, vec![255, 0, 0, 0, 0, 255]);
        let r = s.rotated_cw();
        assert_eq!((r.width, r.height), (1, 2));
        assert_eq!(r.rgb, vec![255, 0, 0, 0, 0, 255]); // red on top, blue below
    }

    #[test]
    fn silence_times_out() {
        let mut c = Console::new(Fake::new(vec![]));
        let t = Instant::now();
        assert!(c.read_until(PROMPT, Duration::from_millis(50)).is_err());
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}
