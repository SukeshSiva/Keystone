//! Writes monitor profiles for Windows: ICC 4.4 with the `MHC2` tag, which makes
//! Windows apply a color mix and three curves to everything on that screen.

use super::engine::{self, Settings, M3, V3};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetSystemTime;

const LUT: usize = 1024;
/// Private tag with the sliders, so that an exported profile can be edited again.
const SLIDERS: &[u8; 4] = b"KsTn";

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Tuning {
    pub monitor: String,
    /// The model, as in the hardware ID.
    pub model: String,
    pub profile: String,
    pub sliders: Settings,
}

struct Out(Vec<u8>);

impl Out {
    fn tag(kind: &[u8; 4]) -> Self {
        let mut o = Self(kind.to_vec());
        o.u32(0);
        o
    }
    fn u16(&mut self, v: u16) {
        self.0.extend(v.to_be_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_be_bytes());
    }
    /// Signed 15.16 fixed point.
    fn fixed(&mut self, v: f64) {
        let v = (v * 65536.0).round_ties_even() as i32;
        self.0.extend(v.to_be_bytes());
    }
}

fn text(s: &str) -> Vec<u8> {
    let utf16: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let mut o = Out::tag(b"mluc");
    o.u32(1);
    o.u32(12);
    o.0.extend(b"enUS");
    o.u32(utf16.len() as u32);
    o.u32(28);
    o.0.extend(utf16);
    o.0
}

fn xyz(v: V3) -> Vec<u8> {
    let mut o = Out::tag(b"XYZ ");
    v.into_iter().for_each(|v| o.fixed(v));
    o.0
}

fn mhc2(s: &Settings, reported: Option<&[f64; 8]>) -> Vec<u8> {
    let lut_bytes = 8 + 4 * LUT as u32;
    let mut o = Out::tag(b"MHC2");
    o.u32(LUT as u32);
    // Nominal brightness: must be valid, but only HDR uses it.
    o.fixed(0.2);
    o.fixed(250.0);
    o.u32(36);
    for c in 0..3 {
        o.u32(84 + c * lut_bytes);
    }
    // Windows wraps the matrix in sRGB-to-XYZ and back, so undo that around ours.
    let srgb = engine::rgb_to_xyz(&engine::SRGB);
    let m = engine::mul(
        &engine::mul(&srgb, &engine::matrix(s, reported)),
        &engine::inv(&srgb),
    );
    for row in m {
        row.into_iter().for_each(|v| o.fixed(v));
        o.fixed(0.0);
    }
    for c in 0..3 {
        o.0.extend(b"sf32");
        o.u32(0);
        for i in 0..LUT {
            o.fixed(engine::curve(s, c, i as f64 / (LUT as f64 - 1.0)));
        }
    }
    o.0
}

/// Adapts the D65 white of screens to the D50 white that ICC version 4 uses.
fn bradford() -> M3 {
    let b = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let from = engine::apply(&b, engine::xy_to_xyz(0.3127, 0.3290));
    let to = engine::apply(&b, [0.9642, 1.0, 0.8249]);
    let mut scale = [[0.0; 3]; 3];
    for i in 0..3 {
        scale[i][i] = to[i] / from[i];
    }
    engine::mul(&engine::mul(&engine::inv(&b), &scale), &b)
}

pub fn build(title: &str, tuning: &Tuning, reported: Option<&[f64; 8]>) -> Vec<u8> {
    let s = &tuning.sliders;
    let chad = bradford();
    let primaries = match reported {
        Some(xy) if s[engine::SRGB_LIMIT] == 0.0 => xy,
        _ => &engine::SRGB,
    };
    let col = engine::mul(&chad, &engine::rgb_to_xyz(primaries));
    let column = |c: usize| xyz([col[0][c], col[1][c], col[2][c]]);

    let mut chad_tag = Out::tag(b"sf32");
    chad.iter().flatten().for_each(|v| chad_tag.fixed(*v));
    let mut gamma = Out::tag(b"curv");
    gamma.u32(1);
    gamma.u16(0x0233); // 2.2
    let mut sliders = Out::tag(b"text");
    sliders
        .0
        .extend(serde_json::to_vec(tuning).unwrap_or_default());
    sliders.0.push(0);

    let tags: [(&[u8; 4], Vec<u8>); 13] = [
        (b"desc", text(title)),
        (b"cprt", text("Made with Keystone")),
        (b"wtpt", xyz([0.9642, 1.0, 0.8249])),
        (b"chad", chad_tag.0),
        (b"rXYZ", column(0)),
        (b"gXYZ", column(1)),
        (b"bXYZ", column(2)),
        (b"rTRC", gamma.0.clone()),
        (b"gTRC", gamma.0.clone()),
        (b"bTRC", gamma.0),
        (b"lumi", xyz([250.0; 3])),
        (b"MHC2", mhc2(s, reported)),
        (SLIDERS, sliders.0),
    ];

    let start = 128 + 4 + 12 * tags.len();
    let mut table = Out(Vec::new());
    let mut body = Vec::new();
    table.u32(tags.len() as u32);
    for (name, data) in &tags {
        table.0.extend(*name);
        table.u32((start + body.len()) as u32);
        table.u32(data.len() as u32);
        body.extend(data);
        body.resize(body.len().next_multiple_of(4), 0);
    }

    let mut o = Out(Vec::new());
    o.u32((start + body.len()) as u32);
    o.u32(0);
    o.u32(0x0440_0000);
    o.0.extend(b"mntrRGB XYZ ");
    let now = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetSystemTime(&mut t);
        t
    };
    for v in [
        now.wYear,
        now.wMonth,
        now.wDay,
        now.wHour,
        now.wMinute,
        now.wSecond,
    ] {
        o.u16(v);
    }
    o.0.extend(b"acspMSFT");
    o.0.resize(68, 0);
    [0.9642, 1.0, 0.8249].into_iter().for_each(|v| o.fixed(v));
    o.0.resize(128, 0);
    o.0.extend(table.0);
    o.0.extend(body);
    o.0
}

fn tag<'a>(icc: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let u32_at = |i: usize| Some(u32::from_be_bytes(icc.get(i..i + 4)?.try_into().ok()?) as usize);
    let count = u32_at(128)?.min(200);
    let entry = (0..count)
        .map(|i| 132 + 12 * i)
        .find(|&at| icc.get(at..at + 4) == Some(name))?;
    let (from, len) = (u32_at(entry + 4)?, u32_at(entry + 8)?);
    icc.get(from..from.checked_add(len)?)
}

/// The red, green, blue and white points of any monitor's profile, if they are plausible.
pub fn primaries(icc: &[u8]) -> Option<[f64; 8]> {
    let back = engine::inv(&bradford());
    let mut out = engine::SRGB;
    for (c, name) in [b"rXYZ", b"gXYZ", b"bXYZ"].into_iter().enumerate() {
        let data = tag(icc, name)?.get(8..20)?;
        let at = |i: usize| i32::from_be_bytes([0, 1, 2, 3].map(|k| data[i * 4 + k]));
        let v = engine::apply(&back, std::array::from_fn(|i| at(i) as f64 / 65536.0));
        let sum: f64 = v.iter().sum();
        (out[c * 2], out[c * 2 + 1]) = (v[0] / sum, v[1] / sum);
    }
    (out[0] > 0.5 && out[3] > 0.45 && (0.01..0.2).contains(&out[5])).then_some(out)
}

/// The sliders a profile made by Keystone was saved with.
pub fn read_tuning(icc: &[u8]) -> Option<Tuning> {
    let json = tag(icc, SLIDERS)?.get(8..)?;
    serde_json::from_slice(json.strip_suffix(&[0]).unwrap_or(json)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tuning() -> Tuning {
        let mut sliders = Settings::default();
        for (k, v) in [("con", 105.5), ("bk", 56.0), ("sat", 96.7), ("l5", 31.9)] {
            sliders.set_key(k, v);
        }
        Tuning {
            monitor: "Pantalla Größe".into(),
            model: "ABC1234".into(),
            profile: "Evening".into(),
            sliders,
        }
    }

    #[test]
    fn sliders_come_back_out_of_a_profile() {
        let icc = build("x", &tuning(), None);
        assert_eq!(read_tuning(&icc), Some(tuning()));
        assert_eq!(
            icc.len(),
            u32::from_be_bytes(icc[..4].try_into().unwrap()) as usize
        );
    }

    #[test]
    fn broken_files_are_refused() {
        let icc = build("x", &tuning(), None);
        for n in (0..icc.len()).step_by(97) {
            let _ = read_tuning(&icc[..n]);
        }
        assert_eq!(read_tuning(b"not a profile"), None);
        let mut bad = icc.clone();
        bad[136..144].fill(0xFF);
        let _ = read_tuning(&bad);
    }

    #[test]
    fn windows_accepts_the_profile() {
        let icc = build(
            "x",
            &tuning(),
            Some(&[0.67, 0.31, 0.27, 0.65, 0.15, 0.05, 0.3127, 0.329]),
        );
        assert!(crate::color::monitors::is_valid_profile(&icc));
        assert!(!crate::color::monitors::is_valid_profile(&icc[..300]));
    }

    /// Compares with a profile and settings line written by MonitorMatch, the app this
    /// engine comes from: `KEYSTONE_REFERENCE=model|settings line|file.icc`.
    #[test]
    #[ignore = "needs files from MonitorMatch"]
    fn same_curves_and_mix_as_monitormatch() {
        let spec = std::env::var("KEYSTONE_REFERENCE").unwrap();
        let mut parts = spec.split('|');
        let (model, line) = (parts.next().unwrap(), parts.next().unwrap());
        let old = std::fs::read(parts.next().unwrap()).unwrap();
        let mut t = tuning();
        t.sliders = crate::color::store::parse_monitormatch(line).unwrap().1;
        let reported = crate::color::monitors::reported_primaries(model);
        assert!(reported.is_some());
        let new = build("x", &t, reported.as_ref());
        for name in [b"MHC2", b"chad", b"rXYZ", b"gXYZ", b"bXYZ"] {
            assert_eq!(tag(&old, name), tag(&new, name), "{name:?}");
        }
    }
}
