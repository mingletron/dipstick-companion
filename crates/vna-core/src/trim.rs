//! Antenna trimming: where the dip is against a target frequency, and how much to cut or add.
//!
//! A resonant element's length scales inversely with frequency, so to move a dip at f_dip to
//! f_target the element becomes f_dip / f_target of its present length. This is how DipStick
//! works out its "SHORTEN x%" too.

use crate::rf::Point;

/// Within this fraction of the target (0.5%) the antenna counts as on target.
pub const ON_TARGET: f64 = 0.005;

/// An SWR dip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dip {
    /// Frequency of the minimum, refined between sweep points.
    pub freq_hz: f64,
    /// SWR at the nearest sweep point.
    pub swr: f64,
    /// The minimum is the first or last point of the sweep, so the real dip may lie outside it.
    pub at_edge: bool,
}

/// The dip at sweep point `i`, refined by fitting a parabola through it and its neighbours.
pub fn dip_at(points: &[Point], i: usize) -> Option<Dip> {
    let p = points.get(i)?;
    let swr = p.s11.swr();
    let at_edge = i == 0 || i + 1 == points.len();
    let mut freq_hz = p.freq_hz as f64;
    if !at_edge {
        let (a, b, c) = (points[i - 1].s11.swr(), swr, points[i + 1].s11.swr());
        let curve = a - 2.0 * b + c;
        if a.is_finite() && c.is_finite() && curve > 0.0 {
            let step = (points[i + 1].freq_hz as f64 - points[i - 1].freq_hz as f64) / 2.0;
            freq_hz += (0.5 * (a - c) / curve).clamp(-0.5, 0.5) * step;
        }
    }
    Some(Dip {
        freq_hz,
        swr,
        at_edge,
    })
}

/// The lowest SWR of the sweep, refined.
pub fn best_dip(points: &[Point]) -> Option<Dip> {
    dip_at(points, crate::rf::best_index(points)?)
}

/// A frequency where the impedance is purely resistive (X = 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resonance {
    pub freq_hz: f64,
    /// Resistance there, in ohms.
    pub r_ohms: f64,
    /// Series resonance (X rising through zero, as at a dipole's or vertical's working
    /// resonance); otherwise parallel (X falling through zero, high R).
    pub series: bool,
}

/// Every X = 0 crossing in the sweep, interpolated between points.
///
/// Z is real exactly where Γ is real, and Im Γ has the sign of X, so this follows Im Γ
/// through zero. Unlike X itself, Im Γ stays finite near an open, so there are no false
/// crossings where X flips between +∞ and −∞.
pub fn resonances(points: &[Point], z0: f64) -> Vec<Resonance> {
    points
        .windows(2)
        .filter_map(|w| {
            let (a, b) = (w[0].s11, w[1].s11);
            if a.im == 0.0 || (a.im < 0.0) == (b.im < 0.0) {
                return None;
            }
            let t = a.im / (a.im - b.im);
            let re = a.re + t * (b.re - a.re);
            let fa = w[0].freq_hz as f64;
            Some(Resonance {
                freq_hz: fa + t * (w[1].freq_hz as f64 - fa),
                r_ohms: if re < 1.0 {
                    z0 * (1.0 + re) / (1.0 - re)
                } else {
                    f64::INFINITY
                },
                series: b.im > a.im,
            })
        })
        .collect()
}

/// How to move a dip onto a target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Advice {
    pub dip: Dip,
    pub target_hz: f64,
    /// Fractional change in element length: negative to shorten, positive to lengthen.
    pub change: f64,
}

impl Advice {
    pub fn new(dip: Dip, target_hz: f64) -> Advice {
        Advice {
            dip,
            target_hz,
            change: dip.freq_hz / target_hz - 1.0,
        }
    }
    /// Dip minus target, in Hz: negative when the dip is below the target (too long).
    pub fn offset_hz(&self) -> f64 {
        self.dip.freq_hz - self.target_hz
    }
    pub fn on_target(&self) -> bool {
        self.change.abs() < ON_TARGET
    }
    /// The length to cut (or extend) to, from the length now, in the same units.
    pub fn new_length(&self, now: f64) -> f64 {
        now * (1.0 + self.change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rf::Gamma;
    use std::f64::consts::TAU;

    fn gamma(r: f64, x: f64) -> Gamma {
        // Γ = (Z − 50) / (Z + 50)
        let (nr, ni, dr, di) = (r - 50.0, x, r + 50.0, x);
        let d = dr * dr + di * di;
        Gamma {
            re: (nr * dr + ni * di) / d,
            im: (ni * dr - nr * di) / d,
        }
    }
    fn swr_points(swr: &[f64], start_hz: u32, step_hz: u32) -> Vec<Point> {
        swr.iter()
            .enumerate()
            .map(|(i, &s)| Point {
                freq_hz: start_hz + i as u32 * step_hz,
                s11: Gamma {
                    re: (s - 1.0) / (s + 1.0),
                    im: 0.0,
                },
            })
            .collect()
    }

    #[test]
    fn dipstick_example() {
        // The H4 on a 70 cm antenna: dip 408.045 MHz, target 435 MHz → "SHORTEN 6.2%"
        let dip = Dip {
            freq_hz: 408.045e6,
            swr: 3.06,
            at_edge: false,
        };
        let a = Advice::new(dip, 435e6);
        assert!((a.change * 100.0 + 6.2).abs() < 0.05, "{}", a.change);
        assert!((a.offset_hz() + 26.955e6).abs() < 1.0);
        assert!(!a.on_target());
        assert!((a.new_length(100.0) - 93.8).abs() < 0.05);
    }

    #[test]
    fn on_target_within_half_a_percent() {
        let at = |f: f64| {
            Advice::new(
                Dip {
                    freq_hz: f,
                    swr: 1.2,
                    at_edge: false,
                },
                14.2e6,
            )
        };
        assert!(at(14.25e6).on_target());
        assert!(!at(14.4e6).on_target());
        assert!(
            at(14.4e6).change > 0.0,
            "a dip above the target means lengthen"
        );
    }

    #[test]
    fn dip_is_refined_between_points() {
        // SWR = 1 + ((f − 10.3)/1)² sampled at 8..13 MHz: the minimum lies between points
        let swr: Vec<f64> = (8..=13).map(|m| 1.0 + (m as f64 - 10.3).powi(2)).collect();
        let d = best_dip(&swr_points(&swr, 8_000_000, 1_000_000)).unwrap();
        assert!((d.freq_hz - 10.3e6).abs() < 1.0, "{}", d.freq_hz);
        assert!(!d.at_edge);
    }

    #[test]
    fn dip_at_the_edge_is_flagged() {
        let d = best_dip(&swr_points(&[1.5, 2.0, 3.0], 1_000_000, 1_000_000)).unwrap();
        assert!(d.at_edge);
        assert_eq!(d.freq_hz, 1e6);
    }

    #[test]
    fn series_rlc_resonance() {
        // 36 Ω, 1 µH, 100 pF in series: resonant at 1/(2π√LC) ≈ 15.915 MHz
        let (r, l, c): (f64, f64, f64) = (36.0, 1e-6, 100e-12);
        let f0 = 1.0 / (TAU * (l * c).sqrt());
        let pts: Vec<Point> = (0..101)
            .map(|i| {
                let f = 10e6 + i as f64 * 0.2e6;
                let w = TAU * f;
                Point {
                    freq_hz: f as u32,
                    s11: gamma(r, w * l - 1.0 / (w * c)),
                }
            })
            .collect();
        let res = resonances(&pts, 50.0);
        assert_eq!(res.len(), 1, "{res:?}");
        assert!(
            (res[0].freq_hz - f0).abs() < 20e3,
            "{} vs {f0}",
            res[0].freq_hz
        );
        assert!((res[0].r_ohms - r).abs() < 0.5);
        assert!(res[0].series);
    }

    #[test]
    fn parallel_resonance_and_no_false_crossings() {
        // A parallel LC (with loss) swept through its resonance: X falls through zero once
        let (r, l, c) = (2000.0, 1e-6, 100e-12);
        let pts: Vec<Point> = (0..101)
            .map(|i| {
                let f = 10e6 + i as f64 * 0.2e6;
                let w = TAU * f;
                // Z = 1 / (1/R + 1/(jωL) + jωC)
                let (gr, gi) = (1.0 / r, w * c - 1.0 / (w * l));
                let d = gr * gr + gi * gi;
                Point {
                    freq_hz: f as u32,
                    s11: gamma(gr / d, -gi / d),
                }
            })
            .collect();
        let res = resonances(&pts, 50.0);
        assert_eq!(res.len(), 1, "{res:?}");
        assert!(!res[0].series);
        assert!(res[0].r_ohms > 1000.0);
    }
}
