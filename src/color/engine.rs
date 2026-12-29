//! The color math: sliders in, tone curves and a 3x3 color mix out.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

pub type M3 = [[f64; 3]; 3];
pub type V3 = [f64; 3];

pub const IDENTITY: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
pub const LUMA: V3 = [0.2126, 0.7152, 0.0722];
/// Red, green, blue and white points as x, y pairs.
pub const SRGB: [f64; 8] = [0.64, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290];

pub fn mul(a: &M3, b: &M3) -> M3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

pub fn apply(m: &M3, v: V3) -> V3 {
    std::array::from_fn(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

pub fn inv(m: &M3) -> M3 {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        [
            (e * i - f * h) / det,
            (c * h - b * i) / det,
            (b * f - c * e) / det,
        ],
        [
            (f * g - d * i) / det,
            (a * i - c * g) / det,
            (c * d - a * f) / det,
        ],
        [
            (d * h - e * g) / det,
            (b * g - a * h) / det,
            (a * e - b * d) / det,
        ],
    ]
}

pub fn xy_to_xyz(x: f64, y: f64) -> V3 {
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// Converts linear RGB with these primaries to XYZ.
pub fn rgb_to_xyz(xy: &[f64; 8]) -> M3 {
    let mut p = [[0.0; 3]; 3];
    for c in 0..3 {
        let v = xy_to_xyz(xy[c * 2], xy[c * 2 + 1]);
        for r in 0..3 {
            p[r][c] = v[r];
        }
    }
    let s = apply(&inv(&p), xy_to_xyz(xy[6], xy[7]));
    for row in &mut p {
        for c in 0..3 {
            row[c] *= s[c];
        }
    }
    p
}

pub fn decode(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

pub fn encode(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

// ---- sliders ----

pub struct Param {
    pub key: &'static str,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

const fn p(key: &'static str, min: f64, max: f64, default: f64) -> Param {
    Param {
        key,
        min,
        max,
        default,
    }
}

const fn around_zero(key: &'static str) -> Param {
    p(key, -100.0, 100.0, 0.0)
}

pub const CONTRAST: usize = 0;
pub const WHITES: usize = 1;
pub const HIGHLIGHTS: usize = 2;
pub const MIDTONES: usize = 3;
pub const SHADOWS: usize = 4;
pub const BLACKS: usize = 5;
pub const BLACK_POINT: usize = 6;
/// Red, green and blue of white, then of the middle grays, then of the dark grays.
pub const WHITE_RGB: usize = 7;
pub const GRAY_RGB: usize = 10;
pub const DARK_RGB: usize = 13;
pub const SATURATION: usize = 16;
/// Hue, saturation and brightness for each of the `BANDS`.
pub const BAND: usize = 17;
pub const SRGB_LIMIT: usize = 41;
pub const COUNT: usize = 42;

pub static PARAMS: [Param; COUNT] = [
    p("con", 20.0, 200.0, 100.0),
    around_zero("wh"),
    around_zero("hi"),
    p("mid", 30.0, 250.0, 100.0),
    around_zero("sh"),
    around_zero("bk"),
    p("blk", -30.0, 30.0, 0.0),
    p("r", 20.0, 150.0, 100.0),
    p("g", 20.0, 150.0, 100.0),
    p("b", 20.0, 150.0, 100.0),
    p("midr", 50.0, 200.0, 100.0),
    p("midg", 50.0, 200.0, 100.0),
    p("midb", 50.0, 200.0, 100.0),
    around_zero("shr"),
    around_zero("shg"),
    around_zero("shb"),
    p("sat", 0.0, 200.0, 100.0),
    around_zero("h0"),
    around_zero("s0"),
    around_zero("l0"),
    around_zero("h1"),
    around_zero("s1"),
    around_zero("l1"),
    around_zero("h2"),
    around_zero("s2"),
    around_zero("l2"),
    around_zero("h3"),
    around_zero("s3"),
    around_zero("l3"),
    around_zero("h4"),
    around_zero("s4"),
    around_zero("l4"),
    around_zero("h5"),
    around_zero("s5"),
    around_zero("l5"),
    around_zero("h6"),
    around_zero("s6"),
    around_zero("l6"),
    around_zero("h7"),
    around_zero("s7"),
    around_zero("l7"),
    p("srgb", 0.0, 1.0, 0.0),
];

pub const BANDS: [&str; 8] = [
    "Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta",
];
pub const BAND_HUES: [f64; 8] = [0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 275.0, 315.0];

/// One monitor's sliders.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings([f64; COUNT]);

impl Default for Settings {
    fn default() -> Self {
        Self(std::array::from_fn(|i| PARAMS[i].default))
    }
}

impl std::ops::Index<usize> for Settings {
    type Output = f64;
    fn index(&self, i: usize) -> &f64 {
        &self.0[i]
    }
}

impl Settings {
    pub fn set(&mut self, i: usize, v: f64) {
        if v.is_finite() {
            self.0[i] = v.clamp(PARAMS[i].min, PARAMS[i].max);
        }
    }

    pub fn set_key(&mut self, key: &str, v: f64) -> bool {
        let found = PARAMS.iter().position(|p| p.key == key);
        if let Some(i) = found {
            self.set(i, v);
        }
        found.is_some()
    }

    pub fn is_default(&self, i: usize) -> bool {
        (self.0[i] - PARAMS[i].default).abs() < 1e-9
    }

    #[cfg(test)]
    pub fn reset(&mut self, sliders: impl IntoIterator<Item = usize>) {
        for i in sliders {
            self.0[i] = PARAMS[i].default;
        }
    }

    pub fn same(&self, other: &Self) -> bool {
        (0..COUNT).all(|i| (self.0[i] - other.0[i]).abs() < 1e-6)
    }

    pub fn is_neutral(&self) -> bool {
        self.same(&Self::default())
    }

    /// Slides red against blue (`warm`) and green against both (`green`) without
    /// touching the overall level, for the three sliders that start at `first`.
    /// Both are in percent.
    pub fn tint(&self, first: usize) -> (f64, f64) {
        let l: V3 = std::array::from_fn(|c| self.0[first + c].ln());
        (
            (l[0] - l[2]) / 2.0 * 100.0,
            (l[1] - (l[0] + l[2]) / 2.0) * 100.0,
        )
    }

    pub fn set_tint(&mut self, first: usize, warm: f64, green: f64) {
        let old: V3 = std::array::from_fn(|c| self.0[first + c].ln());
        let (w, g) = (warm / 100.0, green / 100.0);
        let shape = [w - g / 3.0, 2.0 * g / 3.0, -w - g / 3.0];
        let top = |v: &V3| v.iter().copied().fold(f64::MIN, f64::max);
        // White keeps its strongest channel, so it never clips. Grays keep their average.
        let level = if first == WHITE_RGB {
            top(&old) - top(&shape)
        } else {
            old.iter().sum::<f64>() / 3.0
        };
        for c in 0..3 {
            self.set(first + c, (level + shape[c]).exp());
        }
    }
}

// Saved as { "key": value } with only the sliders that were moved.
impl Serialize for Settings {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let moved: BTreeMap<_, _> = (0..COUNT)
            .filter(|&i| !self.is_default(i))
            .map(|i| (PARAMS[i].key, self.0[i]))
            .collect();
        moved.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut out = Self::default();
        for (key, v) in BTreeMap::<String, f64>::deserialize(d)? {
            out.set_key(&key, v);
        }
        Ok(out)
    }
}

// ---- tone curves ----

/// What one channel (0 red, 1 green, 2 blue) turns a level of 0 to 1 into.
pub fn curve(s: &Settings, channel: usize, x: f64) -> f64 {
    let v = ((x - 0.5) * s[CONTRAST] / 100.0 + 0.5).clamp(0.0, 1.0);
    let v = v.powf(10000.0 / (s[MIDTONES] * s[GRAY_RGB + channel]));
    let v = zones(s, v);
    let tint = 0.06 * s[DARK_RGB + channel] / 100.0 * 6.75 * v * (1.0 - v) * (1.0 - v);
    let v = (v + tint).clamp(0.0, 1.0) * (s[WHITE_RGB + channel] / 100.0);
    let b = s[BLACK_POINT] / 100.0;
    (b + v * (1.0 - b)).clamp(0.0, 1.0)
}

/// Each step keeps black, white and the order of the grays, so any mix of them does too.
fn zones(s: &Settings, mut v: f64) -> f64 {
    v += 0.11 * s[SHADOWS] / 100.0 * 6.75 * v * (1.0 - v) * (1.0 - v);
    v += 0.11 * s[HIGHLIGHTS] / 100.0 * 6.75 * v * v * (1.0 - v);
    v += 0.033 * s[BLACKS] / 100.0 * 23.09 * v * (1.0 - v).powf(8.0);
    (v + 0.033 * s[WHITES] / 100.0 * 23.09 * (1.0 - v) * v.powf(8.0)).clamp(0.0, 1.0)
}

// ---- color mix ----

/// How strongly a hue belongs to each band. The shares add up to 1.
fn shares(hue: f64) -> [f64; 8] {
    let mut w = [0.0; 8];
    for i in 0..8 {
        let from = BAND_HUES[i];
        let to = BAND_HUES.get(i + 1).copied().unwrap_or(360.0);
        if (from..to).contains(&hue) {
            let t = (hue - from) / (to - from);
            w[i] = 1.0 - t;
            w[(i + 1) % 8] += t;
        }
    }
    w
}

pub fn to_hsv([r, g, b]: V3) -> V3 {
    let v = r.max(g).max(b);
    let c = v - r.min(g).min(b);
    let s = if v <= 0.0 { 0.0 } else { c / v };
    let h = if c <= 0.0 {
        0.0
    } else if v == r {
        60.0 * ((g - b) / c)
    } else if v == g {
        60.0 * ((b - r) / c + 2.0)
    } else {
        60.0 * ((r - g) / c + 4.0)
    };
    [h.rem_euclid(360.0), s, v]
}

pub fn from_hsv(h: f64, s: f64, v: f64) -> V3 {
    [5.0, 3.0, 1.0].map(|shift| {
        let k = (shift + h / 60.0) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    })
}

pub fn nearest_band(hue: f64) -> usize {
    let w = shares(hue);
    (0..8).fold(0, |best, i| if w[i] > w[best] { i } else { best })
}

/// Hue and saturation of pure red, green and blue are the six things a 3x3 mix
/// can set exactly. Everything else is a closest fit.
pub fn is_exact(band: usize) -> bool {
    matches!(band, 0 | 3 | 5)
}

/// Hue, saturation and brightness that are left to the fit.
fn fitted(s: &Settings, band: usize) -> V3 {
    let at = BAND + band * 3;
    if is_exact(band) {
        [0.0, 0.0, s[at + 2]]
    } else {
        [s[at], s[at + 1], s[at + 2]]
    }
}

/// Turns each primary toward a neighbor and slides it toward or away from white,
/// then rebalances so that white itself stays put.
fn primaries(s: &Settings) -> M3 {
    let mut a = [[0.0; 3]; 3];
    for (c, band) in [0, 3, 5].into_iter().enumerate() {
        let hue = s[BAND + band * 3] / 100.0 * 0.21;
        let sat = 1.0 + s[BAND + band * 3 + 1] / 200.0;
        let mut p = [0.0; 3];
        p[c] = 1.0;
        p[(c + if hue > 0.0 { 1 } else { 2 }) % 3] = hue.abs();
        let luma: f64 = (0..3).map(|i| p[i] * LUMA[i]).sum();
        for r in 0..3 {
            a[r][c] = p[r] * sat + (1.0 - sat) * luma;
        }
    }
    let k = apply(&inv(&a), [1.0; 3]);
    for row in &mut a {
        for c in 0..3 {
            row[c] *= k[c];
        }
    }
    a
}

/// Exactly what the sliders ask for on one color, and how strongly. Grays never change.
fn wanted(s: &Settings, h: f64, sat: f64, v: f64) -> (V3, f64) {
    let (mut dh, mut ds, mut dl, mut strength) = (0.0, 0.0, 0.0, 0.0);
    for (i, w) in shares(h).into_iter().enumerate() {
        let [a, b, c] = fitted(s, i);
        dh += w * a / 100.0 * 30.0;
        ds += w * b / 100.0;
        dl += w * c / 100.0;
        strength += w * a.abs().max(b.abs()).max(c.abs()) / 100.0;
    }
    // Brightness may pass 1: the screen clips there anyway, and capping it here
    // would cancel the edit.
    let rgb = from_hsv(
        (h + dh + 360.0) % 360.0,
        (sat * (1.0 + ds)).min(1.0),
        v * (1.0 + 0.5 * dl * sat),
    );
    (rgb, strength)
}

/// Windows can only apply one 3x3 mix to the whole screen. Finds the one closest to
/// the sliders, keeping white fixed and favoring the colors that were edited.
fn fit(s: &Settings) -> M3 {
    let mut m = IDENTITY;
    if (0..8).all(|i| fitted(s, i) == [0.0; 3]) {
        return m;
    }
    let (mut aa, mut ab, mut bb) = (0.0, 0.0, 0.0);
    let (mut ra, mut rb) = ([0.0; 3], [0.0; 3]);
    for h in (0..360).step_by(10) {
        for sat in [0.4, 0.7, 1.0] {
            for v in [0.6, 1.0] {
                let x = from_hsv(h as f64, sat, v).map(decode);
                let (t, strength) = wanted(s, h as f64, sat, v);
                let t = t.map(decode);
                let weight = 1.0 + 12.0 * strength / (strength + 0.1);
                let (p, q) = (x[0] - x[2], x[1] - x[2]);
                aa += weight * p * p;
                ab += weight * p * q;
                bb += weight * q * q;
                for r in 0..3 {
                    ra[r] += weight * p * (t[r] - x[r]);
                    rb[r] += weight * q * (t[r] - x[r]);
                }
            }
        }
    }
    let det = aa * bb - ab * ab;
    for r in 0..3 {
        let p = (ra[r] * bb - rb[r] * ab) / det;
        let q = (rb[r] * aa - ra[r] * ab) / det;
        m[r][0] += p;
        m[r][1] += q;
        m[r][2] -= p + q;
    }
    m
}

/// All one-color edits together.
fn single(s: &Settings) -> M3 {
    mul(&primaries(s), &fit(s))
}

/// The whole linear color mix. `reported` are the monitor's own primaries.
pub fn matrix(s: &Settings, reported: Option<&[f64; 8]>) -> M3 {
    let all = s[SATURATION] / 100.0;
    let global: M3 = std::array::from_fn(|r| {
        std::array::from_fn(|c| (if r == c { all } else { 0.0 }) + (1.0 - all) * LUMA[c])
    });
    let a = mul(&global, &single(s));
    match reported {
        Some(xy) if s[SRGB_LIMIT] > 0.0 => mul(&mul(&inv(&rgb_to_xyz(xy)), &rgb_to_xyz(&SRGB)), &a),
        _ => a,
    }
}

/// How far a band's own center moves.
fn shift(m: &M3, band: usize) -> f64 {
    let x = from_hsv(BAND_HUES[band], 0.8, 0.6).map(decode);
    let y = apply(m, x);
    (0..3)
        .map(|r| (encode(y[r]) - encode(x[r])).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// A Windows profile mixes whole colors, so editing one band moves others too.
/// The band that moves most among those left alone, if it is worth a mention.
pub fn side_effect(s: &Settings, band: usize) -> Option<usize> {
    let mut only = Settings::default();
    for i in BAND + band * 3..BAND + band * 3 + 3 {
        only.set(i, s[i]);
    }
    if only.is_neutral() {
        return None;
    }
    let m = single(&only);
    let own = shift(&m, band);
    (0..8)
        .filter(|&i| i != band)
        .map(|i| (i, shift(&m, i)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|&(_, moved)| moved > 0.02 && moved > own * 0.5)
        .map(|(i, _)| i)
}

#[cfg(test)]
pub fn set_all(pairs: &[(usize, f64)]) -> Settings {
    let mut s = Settings::default();
    pairs.iter().for_each(|&(i, v)| s.set(i, v));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(pairs: &[(&str, f64)]) -> Settings {
        let mut s = Settings::default();
        for (k, v) in pairs {
            assert!(s.set_key(k, *v), "{k}");
        }
        s
    }

    /// A repeatable spread of extreme and ordinary settings.
    fn random(seed: &mut u64) -> Settings {
        let mut s = Settings::default();
        for (i, p) in PARAMS.iter().enumerate() {
            *seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let t = (*seed >> 40) as f64 / (1u64 << 24) as f64;
            if *seed >> 33 & 3 != 0 {
                s.set(i, p.min + t * (p.max - p.min));
            }
        }
        s
    }

    #[test]
    fn neutral_changes_nothing() {
        let s = Settings::default();
        for i in 0..=1000 {
            let x = i as f64 / 1000.0;
            assert!((curve(&s, 1, x) - x).abs() < 1e-12);
        }
        let m = matrix(
            &s,
            Some(&[0.67, 0.31, 0.27, 0.65, 0.15, 0.05, 0.3127, 0.329]),
        );
        for r in 0..3 {
            for c in 0..3 {
                assert!((m[r][c] - IDENTITY[r][c]).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn curves_never_reverse_and_white_stays_white() {
        let mut seed = 7;
        for _ in 0..400 {
            let s = random(&mut seed);
            for c in 0..3 {
                let mut last = -1.0;
                for i in 0..=255 {
                    let v = curve(&s, c, i as f64 / 255.0);
                    assert!((0.0..=1.0).contains(&v) && v >= last - 1e-9, "{s:?}");
                    last = v;
                }
            }
            let mut no_limit = s;
            no_limit.reset([SRGB_LIMIT]);
            for v in apply(&matrix(&no_limit, None), [1.0; 3]) {
                assert!((v - 1.0).abs() < 1e-6, "white moved: {v}");
            }
        }
    }

    #[test]
    fn red_green_and_blue_only_move_themselves() {
        for (band, c) in [(0, 0), (3, 1), (5, 2)] {
            let mut s = Settings::default();
            s.set(BAND + band * 3 + 1, -60.0);
            let m = matrix(&s, None);
            for other in 0..3 {
                let mut x = [0.0; 3];
                x[other] = 1.0;
                let y = apply(&m, x);
                // Others may change level a little, never hue or purity.
                let stray = (0..3).filter(|&r| r != other).map(|r| y[r].abs());
                let stray = stray.fold(0.0, f64::max);
                assert_eq!(stray > 1e-9, other == c);
            }
        }
    }

    #[test]
    fn tint_round_trips_and_keeps_the_level() {
        for first in [WHITE_RGB, GRAY_RGB] {
            let mut s = Settings::default();
            for (w, g) in [(6.0, -3.0), (-10.0, 4.0), (0.0, 0.0), (12.5, 8.0)] {
                s.set_tint(first, w, g);
                let (a, b) = s.tint(first);
                assert!((a - w).abs() < 1e-9 && (b - g).abs() < 1e-9);
                let v: V3 = std::array::from_fn(|c| s[first + c]);
                let level = if first == WHITE_RGB {
                    v.iter().copied().fold(0.0, f64::max)
                } else {
                    (v[0] * v[1] * v[2]).cbrt()
                };
                assert!((level - 100.0).abs() < 1e-6, "{level}");
            }
            assert!((0..3).all(|c| (s[first + c] - 100.0).abs() < 25.0));
        }
    }

    #[test]
    fn warm_adds_red_and_takes_blue() {
        let mut s = Settings::default();
        s.set_tint(GRAY_RGB, 10.0, 0.0);
        assert!(curve(&s, 0, 0.5) > 0.5 && curve(&s, 2, 0.5) < 0.5);
        s.set_tint(GRAY_RGB, 0.0, 10.0);
        assert!(curve(&s, 1, 0.5) > 0.5 && curve(&s, 0, 0.5) < 0.5);
    }

    #[test]
    fn settings_survive_saving() {
        let s = set(&[("con", 105.5), ("s7", 76.2), ("srgb", 1.0)]);
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, r#"{"con":105.5,"s7":76.2,"srgb":1.0}"#);
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), s);
        let odd = r#"{"con":9999,"unknown":3}"#;
        assert_eq!(
            serde_json::from_str::<Settings>(odd).unwrap()[CONTRAST],
            200.0
        );
    }

    #[test]
    fn hsv_round_trips() {
        for h in 0..360 {
            let [a, b, c] = to_hsv(from_hsv(h as f64, 0.7, 0.8));
            assert!(
                (a - h as f64).abs() < 1e-6 && (b - 0.7).abs() < 1e-9 && (c - 0.8).abs() < 1e-9
            );
        }
    }

    #[test]
    fn side_effects_are_named() {
        assert_eq!(side_effect(&Settings::default(), 2), None);
        assert!(side_effect(&set(&[("h2", 60.0)]), 2).is_some());
    }
}
