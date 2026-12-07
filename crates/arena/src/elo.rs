//! Match statistics: score, Elo difference with a 95 % error margin,
//! likelihood of superiority (LOS) and draw ratio.
//!
//! These are the formulas cutechess-cli prints at the end of a match:
//!
//! * score `s = (W + D/2) / N`, Elo difference `-400 * log10(1/s - 1)`;
//! * per-game score variance from the trinomial (win/draw/loss) sample,
//!   `var = (W(1-s)² + D(½-s)² + L(0-s)²) / N`, standard error of the mean
//!   `sqrt(var / N)`, 95 % interval `s ± 1.959964 * stderr`, and the
//!   symmetric Elo margin `(elo(s + m) - elo(s - m)) / 2`;
//! * `LOS = ½ (1 + erf((W - L) / sqrt(2 (W + L))))` (draws ignored).

/// z-score of the two-sided 95 % confidence interval.
const Z_95: f64 = 1.959964;

/// Wins, draws and losses from one engine's point of view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wdl {
    /// Games won.
    pub wins: u32,
    /// Games drawn.
    pub draws: u32,
    /// Games lost.
    pub losses: u32,
}

impl Wdl {
    /// Number of games.
    pub fn games(&self) -> u32 {
        self.wins + self.draws + self.losses
    }

    /// Points scored (a draw is half a point).
    pub fn points(&self) -> f64 {
        f64::from(self.wins) + f64::from(self.draws) / 2.0
    }

    /// Score fraction `(W + D/2) / N`, or `None` if no game was played.
    pub fn score(&self) -> Option<f64> {
        let n = self.games();
        (n > 0).then(|| self.points() / f64::from(n))
    }

    /// Fraction of games drawn, or `None` if no game was played.
    pub fn draw_ratio(&self) -> Option<f64> {
        let n = self.games();
        (n > 0).then(|| f64::from(self.draws) / f64::from(n))
    }

    /// Elo difference and its 95 % margin (see the [module docs](self)), or
    /// `None` if no game was played. The difference is `±inf` for a score
    /// of exactly 0 or 1; the margin is `inf` when the interval reaches 0
    /// or 1.
    pub fn elo(&self) -> Option<EloEstimate> {
        let s = self.score()?;
        let n = f64::from(self.games());
        let (w, d, l) = (
            f64::from(self.wins),
            f64::from(self.draws),
            f64::from(self.losses),
        );
        let var = (w * (1.0 - s).powi(2) + d * (0.5 - s).powi(2) + l * s.powi(2)) / n;
        let m = Z_95 * (var / n).sqrt();
        let margin = if s - m <= 0.0 || s + m >= 1.0 {
            f64::INFINITY
        } else {
            (elo_from_score(s + m) - elo_from_score(s - m)) / 2.0
        };
        Some(EloEstimate {
            diff: elo_from_score(s),
            margin,
        })
    }

    /// Likelihood of superiority in `[0, 1]`, or `None` if every game was
    /// drawn (or none was played).
    pub fn los(&self) -> Option<f64> {
        let decisive = f64::from(self.wins + self.losses);
        if decisive == 0.0 {
            return None;
        }
        let x = (f64::from(self.wins) - f64::from(self.losses)) / (2.0 * decisive).sqrt();
        Some(0.5 * (1.0 + erf(x)))
    }
}

impl core::ops::Add for Wdl {
    type Output = Wdl;

    fn add(self, rhs: Wdl) -> Wdl {
        Wdl {
            wins: self.wins + rhs.wins,
            draws: self.draws + rhs.draws,
            losses: self.losses + rhs.losses,
        }
    }
}

/// An Elo difference with its symmetric 95 % margin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EloEstimate {
    /// Elo difference (may be `±inf`).
    pub diff: f64,
    /// Half-width of the 95 % interval (may be `inf`).
    pub margin: f64,
}

impl core::fmt::Display for EloEstimate {
    /// `"123.4 +/- 45.6"`; infinite values print as `+inf`, `-inf`, `inf`.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let fmt_val = |v: f64| {
            if v == f64::INFINITY {
                "+inf".to_owned()
            } else if v == f64::NEG_INFINITY {
                "-inf".to_owned()
            } else {
                format!("{v:.1}")
            }
        };
        let margin = if self.margin.is_finite() {
            format!("{:.1}", self.margin)
        } else {
            "inf".to_owned()
        };
        write!(f, "{} +/- {margin}", fmt_val(self.diff))
    }
}

/// Elo difference for a score fraction: `-400 * log10(1/s - 1)`;
/// `-inf` at 0 and `+inf` at 1.
pub fn elo_from_score(s: f64) -> f64 {
    if s <= 0.0 {
        f64::NEG_INFINITY
    } else if s >= 1.0 {
        f64::INFINITY
    } else {
        // `+ 0.0` turns the -0.0 of an even score into 0.0.
        -400.0 * (1.0 / s - 1.0).log10() + 0.0
    }
}

/// The error function, Abramowitz & Stegun formula 7.1.26 (absolute error
/// below 1.5e-7).
pub fn erf(x: f64) -> f64 {
    const P: f64 = 0.327_591_1;
    const A: [f64; 5] = [
        0.254_829_592,
        -0.284_496_736,
        1.421_413_741,
        -1.453_152_027,
        1.061_405_429,
    ];
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let x = x.abs();
    let t = 1.0 / (1.0 + P * x);
    let poly = A.iter().rev().fold(0.0, |acc, &a| acc * t + a) * t;
    sign * (1.0 - poly * (-x * x).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wdl(wins: u32, draws: u32, losses: u32) -> Wdl {
        Wdl {
            wins,
            draws,
            losses,
        }
    }

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() < eps
    }

    #[test]
    fn elo_from_known_scores() {
        assert!(close(elo_from_score(0.75), 190.8485, 1e-3));
        assert!(close(elo_from_score(0.5), 0.0, 1e-12));
        assert!(close(elo_from_score(0.25), -190.8485, 1e-3));
        assert_eq!(elo_from_score(1.0), f64::INFINITY);
        assert_eq!(elo_from_score(0.0), f64::NEG_INFINITY);
    }

    #[test]
    fn erf_matches_reference_values() {
        assert!(close(erf(0.0), 0.0, 2e-7));
        assert!(close(erf(0.5), 0.520_499_877_8, 2e-7));
        assert!(close(erf(1.0), 0.842_700_792_9, 2e-7));
        assert!(close(erf(-0.3), -0.328_626_759_5, 2e-7));
        assert!(close(erf(5.0), 1.0, 2e-7));
    }

    #[test]
    fn trinomial_margin_hand_computed() {
        // W=10 D=5 L=5: s = 0.625, var = 3.4375/20, stderr = sqrt(var/20),
        // m = 1.959964 * stderr ≈ 0.18170; (elo(s+m) - elo(s-m)) / 2.
        let e = wdl(10, 5, 5).elo().unwrap();
        assert!(close(e.diff, 88.7395, 1e-3), "{e:?}");
        assert!(close(e.margin, 143.8749, 1e-3), "{e:?}");
        assert_eq!(e.to_string(), "88.7 +/- 143.9");
    }

    #[test]
    fn los_and_draw_ratio() {
        let r = wdl(10, 5, 5);
        assert!(close(r.los().unwrap(), 0.901_647, 1e-6));
        assert!(close(r.draw_ratio().unwrap(), 0.25, 1e-12));
        assert!(close(wdl(5, 3, 5).los().unwrap(), 0.5, 2e-7));
        assert_eq!(wdl(0, 4, 0).los(), None);
    }

    #[test]
    fn even_score_is_zero_elo() {
        let e = wdl(3, 4, 3).elo().unwrap();
        assert!(close(e.diff, 0.0, 1e-9));
        assert!(e.margin.is_finite() && e.margin > 0.0);
    }

    #[test]
    fn edge_cases() {
        assert_eq!(Wdl::default().score(), None);
        assert_eq!(Wdl::default().elo(), None);
        assert_eq!(Wdl::default().los(), None);
        assert_eq!(Wdl::default().draw_ratio(), None);
        let all_wins = wdl(4, 0, 0).elo().unwrap();
        assert_eq!(all_wins.to_string(), "+inf +/- inf");
        assert_eq!(wdl(0, 0, 4).elo().unwrap().to_string(), "-inf +/- inf");
        // A score so lopsided that the interval reaches 1.
        assert_eq!(wdl(9, 1, 0).elo().unwrap().margin, f64::INFINITY);
        assert_eq!(wdl(0, 2, 0).elo().unwrap().to_string(), "0.0 +/- 0.0");
    }
}
