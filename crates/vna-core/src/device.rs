//! Finding the NanoVNA on USB and reading what it is.

use crate::console::Console;
use anyhow::Result;
use serialport::{SerialPort, SerialPortType};
use std::time::Duration;

/// NanoVNA firmware enumerates as ST's VID with ChibiOS's CDC PID
pub const VID: u16 = 0x0483;
pub const PID: u16 = 0x5740;

#[derive(Clone, Debug, Default)]
pub struct DeviceInfo {
    pub port: String,
    pub board: String,       // "NanoVNA-H 4"
    pub firmware: String,    // "Dude Tested edition DT-1.16 (portrait screens)" or the version line
    pub version: String,     // "1.2.52"
    pub max_points: u16,     // "p:201"
    pub lcd: (usize, usize), // "Lcd:480x320"
    pub portrait: bool,      // DipStick draws in portrait
}

/// The serial port of the first NanoVNA plugged in: COM3 on Windows, /dev/ttyACM0 on Linux,
/// /dev/cu.usbmodem… on macOS (which also lists a /dev/tty.* twin for the same port: skipped).
pub fn find_port() -> Option<String> {
    serialport::available_ports()
        .ok()?
        .into_iter()
        .find_map(|p| match &p.port_type {
            SerialPortType::UsbPort(u)
                if u.vid == VID && u.pid == PID && !p.port_name.contains("/tty.") =>
            {
                Some(p.port_name)
            }
            _ => None,
        })
}

pub fn open(port_name: &str) -> Result<(Console<Box<dyn SerialPort>>, DeviceInfo)> {
    let port = serialport::new(port_name, 115_200)
        .timeout(Duration::from_millis(200))
        .open()
        .map_err(|e| anyhow::anyhow!(open_error(port_name, &e)))?;
    let mut c = Console::new(port);
    c.sync()?;
    let mut info = parse_info(&c.text("info")?);
    info.port = port_name.to_string();
    if info.version.is_empty() {
        info.version = c.text("version")?;
    }
    Ok((c, info))
}

/// Why a port wouldn't open, and what to do about it on this system.
fn open_error(port: &str, e: &serialport::Error) -> String {
    let denied = matches!(
        e.kind(),
        serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied)
    );
    let what = if cfg!(target_os = "linux") && denied {
        "Your user isn't allowed to open it: install the udev rule from the README \
         (or join the dialout group, uucp on Arch), then unplug the analyzer and plug it back in"
    } else if cfg!(windows) && denied {
        "Another program has it open (a terminal, NanoVNA-Saver, the DipStick install kit): close it"
    } else {
        "Is another program using it? Close any terminal or NanoVNA program that has it open"
    };
    format!("Can't open {port}: {e}. {what}.")
}

pub fn parse_info(s: &str) -> DeviceInfo {
    let mut d = DeviceInfo {
        max_points: 101,
        lcd: (320, 240),
        ..Default::default()
    };
    for line in s.lines().map(str::trim) {
        if let Some(b) = line.strip_prefix("Board: ") {
            d.board = b.to_string();
        } else if let Some(v) = line.strip_prefix("Version: ") {
            d.version = v.split_whitespace().next().unwrap_or("").to_string();
            if let Some(p) = field(v, "p:") {
                d.max_points = p.parse().unwrap_or(101);
            }
            if let Some((w, h)) = field(v, "Lcd:").and_then(|l| l.split_once('x')) {
                if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                    d.lcd = (w, h);
                }
            }
        } else if line.contains("Dude Tested")
            || (line.starts_with("DipStick") && !line.contains("http"))
        {
            // "Dude Tested edition DT-1.16 (portrait screens)"; skip the "Support DipStick: https://…" line
            d.firmware = line.to_string();
            d.portrait = true;
        }
    }
    if d.firmware.is_empty() {
        d.firmware = format!("NanoVNA firmware {}", d.version);
    }
    d
}

/// "1.2.52 [p:201, IF:12k, ADC:384k, Lcd:480x320]" → value after `key`, up to `,` or `]`
fn field<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let i = s.find(key)? + key.len();
    let rest = &s[i..];
    Some(rest[..rest.find([',', ']']).unwrap_or(rest.len())].trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn h4_dipstick() {
        let s = "Board: NanoVNA-H 4\n2019-2024 Copyright @DiSlord (based on @edy555 source)\nDude Tested edition DT-1.16 (portrait screens)\n  Support DipStick: https://buymeacoffee.com/hamradiodude\nVersion: 1.2.52 [p:201, IF:12k, ADC:384k, Lcd:480x320]\n";
        let d = parse_info(s);
        assert_eq!(d.board, "NanoVNA-H 4");
        assert_eq!(d.version, "1.2.52");
        assert_eq!(d.max_points, 201);
        assert_eq!(d.lcd, (480, 320));
        assert!(d.portrait);
        assert_eq!(d.firmware, "Dude Tested edition DT-1.16 (portrait screens)");
    }
    #[test]
    fn stock() {
        let d = parse_info(
            "Board: NanoVNA-H\nVersion: 1.2.40 [p:101, IF:12k, ADC:192k, Lcd:320x240]\n",
        );
        assert_eq!((d.max_points, d.lcd, d.portrait), (101, (320, 240), false));
    }
}
