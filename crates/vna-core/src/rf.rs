//! Reflection maths: SWR, impedance, return loss.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gamma {
    pub re: f64,
    pub im: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub freq_hz: u32,
    pub s11: Gamma,
}

impl Gamma {
    pub fn mag(self) -> f64 {
        self.re.hypot(self.im)
    }
    /// SWR; infinite for |Γ| >= 1 (an open or short reads a hair over 1).
    pub fn swr(self) -> f64 {
        let g = self.mag();
        if g >= 1.0 {
            f64::INFINITY
        } else {
            (1.0 + g) / (1.0 - g)
        }
    }
    /// Return loss in dB (positive; 0 for an open or short, which can read a hair over |Γ| = 1).
    pub fn return_loss_db(self) -> f64 {
        (-20.0 * self.mag().max(1e-12).log10()).max(0.0)
    }
    /// Impedance R + jX against `z0` ohms: Z = z0 (1 + Γ) / (1 − Γ).
    pub fn impedance(self, z0: f64) -> (f64, f64) {
        let (nr, ni) = (1.0 + self.re, self.im);
        let (dr, di) = (1.0 - self.re, -self.im);
        let d = dr * dr + di * di;
        if d == 0.0 {
            return (f64::INFINITY, 0.0);
        }
        (z0 * (nr * dr + ni * di) / d, z0 * (ni * dr - nr * di) / d)
    }
}

/// Index of the lowest-SWR point.
pub fn best_index(points: &[Point]) -> Option<usize> {
    (0..points.len()).min_by(|&a, &b| points[a].s11.swr().total_cmp(&points[b].s11.swr()))
}

/// Index of the point closest in frequency to `freq_hz`.
pub fn nearest_index(points: &[Point], freq_hz: u32) -> Option<usize> {
    (0..points.len()).min_by_key(|&i| points[i].freq_hz.abs_diff(freq_hz))
}

/// The lowest-SWR point.
pub fn best(points: &[Point]) -> Option<&Point> {
    best_index(points).map(|i| &points[i])
}

/// Edges of the stretch around the best point where SWR stays at or below `limit`,
/// interpolated between points. None if even the best point is above it.
pub fn bandwidth(points: &[Point], limit: f64) -> Option<(f64, f64)> {
    let i = best_index(points)?;
    if points[i].s11.swr() > limit {
        return None;
    }
    let edge = |a: &Point, b: &Point| {
        let (sa, sb) = (a.s11.swr(), b.s11.swr());
        if !sb.is_finite() || sa == sb {
            return b.freq_hz as f64;
        }
        let t = ((limit - sa) / (sb - sa)).clamp(0.0, 1.0);
        a.freq_hz as f64 + t * (b.freq_hz as f64 - a.freq_hz as f64)
    };
    let mut lo = points[0].freq_hz as f64;
    for j in (0..i).rev() {
        if points[j].s11.swr() > limit {
            lo = edge(&points[j + 1], &points[j]);
            break;
        }
    }
    let mut hi = points[points.len() - 1].freq_hz as f64;
    for j in i + 1..points.len() {
        if points[j].s11.swr() > limit {
            hi = edge(&points[j - 1], &points[j]);
            break;
        }
    }
    Some((lo, hi))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn g(re: f64, im: f64) -> Gamma {
        Gamma { re, im }
    }

    #[test]
    fn matched_load() {
        assert_eq!(g(0.0, 0.0).swr(), 1.0);
        assert_eq!(g(0.0, 0.0).impedance(50.0), (50.0, 0.0));
    }
    #[test]
    fn hundred_ohms() {
        // 100 ohm: Γ = 1/3, SWR 2, RL 9.54 dB
        let x = g(1.0 / 3.0, 0.0);
        assert!((x.swr() - 2.0).abs() < 1e-12);
        assert!((x.return_loss_db() - 9.542).abs() < 1e-3);
        let (r, j) = x.impedance(50.0);
        assert!((r - 100.0).abs() < 1e-9 && j.abs() < 1e-9);
    }
    #[test]
    fn inductive() {
        // 50 + j50: Γ = j50 / (100 + j50) = 0.2 + 0.4j
        let (r, x) = g(0.2, 0.4).impedance(50.0);
        assert!((r - 50.0).abs() < 1e-9 && (x - 50.0).abs() < 1e-9);
    }
    #[test]
    fn open_is_infinite() {
        assert!(g(1.0001, 0.0).swr().is_infinite());
        assert_eq!(g(1.0001, 0.0).return_loss_db(), 0.0);
    }
    #[test]
    fn nearest_point() {
        let pts: Vec<Point> = (0..5)
            .map(|i| Point {
                freq_hz: 400_000_000 + i * 10_000_000,
                s11: g(0.0, 0.0),
            })
            .collect();
        assert_eq!(nearest_index(&pts, 422_000_000), Some(2));
        assert_eq!(nearest_index(&pts, 1), Some(0));
        assert_eq!(nearest_index(&pts, u32::MAX), Some(4));
        assert_eq!(nearest_index(&[], 1), None);
    }
    #[test]
    fn two_to_one_bandwidth() {
        // SWR 3, 1.5, 1, 1.5, 3 at 1..5 MHz → 2:1 edges halfway between 1.5 and 3
        let gam = |s: f64| (s - 1.0) / (s + 1.0);
        let pts: Vec<Point> = [3.0, 1.5, 1.0, 1.5, 3.0]
            .iter()
            .enumerate()
            .map(|(i, &s)| Point {
                freq_hz: (i as u32 + 1) * 1_000_000,
                s11: g(gam(s), 0.0),
            })
            .collect();
        let (lo, hi) = bandwidth(&pts, 2.0).unwrap();
        assert!(
            (lo - 1_666_666.7).abs() < 1.0 && (hi - 4_333_333.3).abs() < 1.0,
            "{lo} {hi}"
        );
        assert!(bandwidth(&pts, 0.9).is_none());
    }
}
