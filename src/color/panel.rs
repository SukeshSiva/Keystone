//! What is known about a monitor's screen, and what follows from it for matching.

use super::engine::{self, Settings, BAND, M3, V3};
use serde::{Deserialize, Serialize};

/// The kind of screen. No monitor tells Windows, so the user can.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Unknown,
    Ips,
    Va,
    Tn,
    Oled,
    MiniLed,
}

impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Unknown,
        Self::Ips,
        Self::Va,
        Self::Tn,
        Self::Oled,
        Self::MiniLed,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown => "Not sure",
            Self::Ips => "IPS",
            Self::Va => "VA",
            Self::Tn => "TN",
            Self::Oled => "OLED",
            Self::MiniLed => "Mini LED",
        }
    }

    /// How bright its black is, as a part of white. Typical for the kind.
    fn black(self) -> f64 {
        match self {
            Self::Unknown | Self::Ips => 1.0 / 1000.0,
            Self::Va => 1.0 / 3000.0,
            Self::Tn => 1.0 / 800.0,
            Self::Oled => 0.0,
            Self::MiniLed => 1.0 / 10000.0,
        }
    }

    /// How far a look at it can be off, in visible steps, because the picture changes
    /// with the angle.
    fn wobble(self) -> f64 {
        match self {
            Self::Tn => 1.5,
            Self::Va => 0.7,
            _ => 0.0,
        }
    }
}

/// Where a gamut is known from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Monitor,
    Windows,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Specs {
    /// Bits per color that the screen has, if the monitor says so.
    pub own_bits: Option<u32>,
    /// Bits per color that Windows sends.
    pub sent_bits: Option<u32>,
    pub gamut: Option<([f64; 8], Source)>,
}

impl Specs {
    /// What gets through to the eye.
    pub fn bits(&self) -> u32 {
        let known = self.own_bits.into_iter().chain(self.sent_bits);
        known.min().unwrap_or(8)
    }

    /// For the user, such as "8-bit · 104% sRGB".
    pub fn words(&self) -> String {
        let mut out = match (self.own_bits, self.sent_bits) {
            (Some(own), Some(sent)) if sent < own => {
                format!("{own}-bit, Windows sends {sent}-bit")
            }
            (Some(bits), _) => format!("{bits}-bit"),
            (None, Some(bits)) => format!("{bits}-bit, says Windows"),
            (None, None) => "Color depth unknown".to_owned(),
        };
        if let Some((g, from)) = &self.gamut {
            let part = area(g) / area(&engine::SRGB) * 100.0;
            out += &format!("  ·  colors {part:.0}% of sRGB");
            if *from == Source::Windows {
                out += ", says Windows";
            }
        }
        out
    }
}

/// The size of the color triangle.
fn area(g: &[f64; 8]) -> f64 {
    ((g[2] - g[0]) * (g[5] - g[1]) - (g[4] - g[0]) * (g[3] - g[1])).abs() / 2.0
}

/// How the monitor that is matched looks to the eye next to the other one.
#[derive(Clone, Debug)]
pub struct Eye {
    pub reported: Option<[f64; 8]>,
    xyz: M3,
    black: f64,
    /// How far apart the two blacks are. No slider can bridge that.
    gap: f64,
    /// What a careful look can still be off by.
    pub blur: f64,
}

impl Eye {
    pub fn new(target: (&Specs, Kind), reference: Kind, reported: Option<[f64; 8]>) -> Self {
        let (specs, kind) = target;
        let mut xyz = engine::rgb_to_xyz(&specs.gamut.map_or(engine::SRGB, |g| g.0));
        for (row, white) in xyz.iter_mut().zip([0.9505, 1.0, 1.089]) {
            row.iter_mut().for_each(|v| *v /= white);
        }
        // The rounding to one level.
        let step = 100.0 / (2f64.powi(specs.bits() as i32) - 1.0) / 12f64.sqrt();
        Self {
            reported,
            xyz,
            black: kind.black(),
            gap: (kind.black() - reference.black()).abs(),
            blur: step.hypot(kind.wobble()).hypot(reference.wobble()),
        }
    }

    /// Linear light from the monitor as Lab.
    pub fn lab(&self, v: V3) -> V3 {
        let f = |t: f64| {
            if t > 0.008856 {
                t.cbrt()
            } else {
                7.787 * t + 16.0 / 116.0
            }
        };
        let light = v.map(|v| self.black + (1.0 - self.black) * v);
        let [x, y, z] = engine::apply(&self.xyz, light).map(f);
        [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
    }

    /// How much a spot this light says about the sliders. In the dark, the difference
    /// between the two blacks is in the way.
    pub fn clear(&self, lightness: f64) -> f64 {
        if self.gap == 0.0 {
            return 1.0;
        }
        let y = ((lightness + 16.0) / 116.0).max(0.0).powi(3);
        (y / (y + 10.0 * self.gap)).sqrt()
    }
}

impl Default for Eye {
    fn default() -> Self {
        Self::new((&Specs::default(), Kind::Unknown), Kind::Unknown, None)
    }
}

/// The red, green and blue sliders that should make the target's pure colors look like
/// the reference's, going by what is known of both. Colors set before stay.
pub fn first_guess(start: &Settings, target: &Specs, reference: &Specs) -> Settings {
    let (Some((own, _)), Some((other, _))) = (target.gamut, reference.gamut) else {
        return *start;
    };
    if (BAND - 1..engine::COUNT).any(|i| !start.is_default(i)) {
        return *start;
    }
    let goal = engine::mul(
        &engine::inv(&engine::rgb_to_xyz(&own)),
        &engine::rgb_to_xyz(&other),
    );
    let miss = |s: &Settings| -> f64 {
        let m = engine::matrix(s, None);
        let all = m.iter().flatten().zip(goal.iter().flatten());
        all.map(|(a, b)| (a - b).powi(2)).sum()
    };
    let (mut best, mut least) = (*start, miss(start));
    let mut step = 16.0;
    while step > 0.2 {
        let mut better = false;
        for band in [0, 3, 5] {
            for i in [BAND + band * 3, BAND + band * 3 + 1] {
                for by in [-step, step] {
                    let mut t = best;
                    t.set(i, best[i] + by);
                    let m = miss(&t);
                    if m < least {
                        (best, least, better) = (t, m, true);
                    }
                }
            }
        }
        if !better {
            step /= 2.0;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: [f64; 8] = [0.68, 0.32, 0.265, 0.69, 0.15, 0.06, 0.3127, 0.329];

    fn specs(gamut: Option<[f64; 8]>) -> Specs {
        Specs {
            gamut: gamut.map(|g| (g, Source::Monitor)),
            ..Default::default()
        }
    }

    #[test]
    fn the_first_guess_follows_the_gamuts() {
        let start = Settings::default();
        let (srgb, wide) = (specs(Some(engine::SRGB)), specs(Some(WIDE)));
        // A wide screen is toned down to look like a normal one, and the other way around.
        let green = BAND + 3 * 3 + 1;
        assert!(first_guess(&start, &wide, &srgb)[green] < -5.0);
        assert!(first_guess(&start, &srgb, &wide)[green] > 5.0);
        assert!(first_guess(&start, &srgb, &srgb).is_neutral());
        // Nothing known, or colors that are already set: nothing changes.
        assert!(first_guess(&start, &wide, &specs(None)).is_neutral());
        let set = engine::set_all(&[(green, 12.0)]);
        assert_eq!(first_guess(&set, &wide, &srgb), set);
    }

    #[test]
    fn the_monitor_is_asked_before_windows() {
        let s = |own_bits, sent_bits| Specs {
            own_bits,
            sent_bits,
            gamut: None,
        };
        assert_eq!(s(Some(10), Some(8)).bits(), 8);
        assert_eq!(s(Some(10), Some(8)).words(), "10-bit, Windows sends 8-bit");
        assert_eq!(s(Some(10), Some(10)).words(), "10-bit");
        assert_eq!(s(None, Some(8)).words(), "8-bit, says Windows");
        assert_eq!(s(None, None).words(), "Color depth unknown");
    }

    #[test]
    fn the_dark_says_less_when_the_blacks_differ() {
        let eye = |a, b| Eye::new((&specs(None), a), b, None);
        assert_eq!(eye(Kind::Ips, Kind::Ips).clear(5.0), 1.0);
        let oled = eye(Kind::Ips, Kind::Oled);
        assert!(oled.clear(5.0) < 0.7 && oled.clear(80.0) > 0.95);
        assert!(eye(Kind::Tn, Kind::Ips).blur > eye(Kind::Ips, Kind::Ips).blur);
    }
}
