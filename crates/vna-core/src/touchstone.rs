//! Touchstone v1 `.s1p`: frequency in Hz, S11 as real/imaginary, 50 ohm.

use crate::rf::Point;
use std::fmt::Write;

pub fn s1p(points: &[Point], comment: &str) -> String {
    let mut s = String::new();
    for line in comment.lines() {
        let _ = writeln!(s, "! {line}");
    }
    s.push_str("# HZ S RI R 50\n");
    for p in points {
        let _ = writeln!(s, "{} {:.9} {:.9}", p.freq_hz, p.s11.re, p.s11.im);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rf::Gamma;
    #[test]
    fn format() {
        let p = [Point {
            freq_hz: 14_000_000,
            s11: Gamma { re: 0.5, im: -0.25 },
        }];
        assert_eq!(
            s1p(&p, "DipStick"),
            "! DipStick\n# HZ S RI R 50\n14000000 0.500000000 -0.250000000\n"
        );
    }
}
