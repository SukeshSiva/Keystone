//! Test screens and pictures. All are drawn by code, except the photos that come with
//! Windows and pictures the user opens.

use super::engine::{self, from_hsv, V3};
use crate::ipc::wide;
use std::path::PathBuf;
use std::sync::OnceLock;
use windows_sys::Win32::Graphics::GdiPlus::{
    GdipCreateBitmapFromFile, GdipCreateBitmapFromScan0, GdipDeleteGraphics, GdipDisposeImage,
    GdipDrawImageRectI, GdipGetImageGraphicsContext, GdipGetImageHeight, GdipGetImageWidth,
    GdipSetInterpolationMode, GdiplusStartup, GdiplusStartupInput,
};

/// Gets x and y from 0 to 1 across the screen, and the screen's width / height.
type Shader = fn(f64, f64, f64) -> V3;

#[derive(Clone)]
enum Kind {
    /// Colors side by side, as 0xRRGGBB.
    Bars(Vec<u32>),
    Drawn(Shader),
    Photo(PathBuf),
}

#[derive(Clone)]
pub struct Screen {
    pub name: String,
    pub group: &'static str,
    kind: Kind,
}

pub const PURE: &str = "Pure colors";
const GRAYS: &str = "Grays";
const COLORS: &str = "Colors";
const PICTURES: &str = "Pictures";
const PHOTOS: &str = "Photos";
const MINE: &str = "Yours";

fn gray(v: u32) -> u32 {
    v << 16 | v << 8 | v
}

pub fn unpack(c: u32) -> V3 {
    [16, 8, 0].map(|s| (c >> s & 255) as f64 / 255.0)
}

fn pack(c: V3) -> u32 {
    c.into_iter()
        .fold(0, |o, v| o << 8 | (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32)
}

pub fn all() -> Vec<Screen> {
    let bars = |group, name: &str, c: Vec<u32>| Screen {
        name: name.into(),
        group,
        kind: Kind::Bars(c),
    };
    let draw = |group, name: &str, f: Shader| Screen {
        name: name.into(),
        group,
        kind: Kind::Drawn(f),
    };
    let grays = |v: &[u32]| v.iter().copied().map(gray).collect::<Vec<_>>();
    let shades = |hue: usize| {
        (0..5)
            .map(|i| pack(shade_rows((i as f64 + 0.5) / 5.0, 0.0, [hue; 3])))
            .collect::<Vec<_>>()
    };
    let mut l = vec![
        bars(PURE, "White", vec![0xFFFFFF]),
        draw(PURE, "Black", black),
        bars(PURE, "Mid gray", vec![gray(128)]),
        bars(PURE, "Red", vec![0xFF0000]),
        bars(PURE, "Green", vec![0x00FF00]),
        bars(PURE, "Blue", vec![0x0000FF]),
        bars(GRAYS, "Light gray", vec![gray(192)]),
        bars(GRAYS, "Dark gray", vec![gray(48)]),
        bars(
            GRAYS,
            "Gray steps",
            grays(&[0, 32, 64, 96, 128, 160, 192, 224, 255]),
        ),
        bars(
            GRAYS,
            "Darkest and brightest",
            grays(&[0, 5, 10, 20, 30, 225, 235, 245, 250, 255]),
        ),
        draw(GRAYS, "Gray and its shades", |x, y, _| match y < 0.6 {
            true => [128.0 / 255.0; 3],
            false => [[32.0, 80.0, 128.0, 176.0, 224.0][((x * 5.0) as usize).min(4)] / 255.0; 3],
        }),
        draw(GRAYS, "Smooth ramps", smooth_gray),
        draw(GRAYS, "Tinted grays", tinted_grays),
        bars(
            COLORS,
            "Skin tones",
            vec![0xF3D0BA, 0xC69682, 0x966954, 0x735244, 0x4B3228],
        ),
        bars(
            COLORS,
            "Strong colors",
            vec![
                0xFF0000, 0x00FF00, 0x0000FF, 0x00FFFF, 0xFF00FF, 0xFFFF00, 0x627A9D, 0x576C43,
            ],
        ),
        bars(
            COLORS,
            "Pastels",
            vec![
                0xF4C7C3, 0xFCE8B2, 0xD5E8C8, 0xB7E1CD, 0xC3DDF4, 0xCFCBEF, 0xEBC9E4, 0xE9E4DA,
            ],
        ),
        draw(COLORS, "Red and its shades", |x, y, _| {
            pure_and_shades(x, y, 0)
        }),
        draw(COLORS, "Green and its shades", |x, y, _| {
            pure_and_shades(x, y, 3)
        }),
        draw(COLORS, "Blue and its shades", |x, y, _| {
            pure_and_shades(x, y, 5)
        }),
        bars(COLORS, "Shades of red", shades(0)),
        bars(COLORS, "Shades of green", shades(3)),
        bars(COLORS, "Shades of blue", shades(5)),
        draw(COLORS, "Shades: red, green, blue", |x, y, _| {
            shade_rows(x, y, [0, 3, 5])
        }),
        draw(COLORS, "Shades: aqua, magenta, yellow", |x, y, _| {
            shade_rows(x, y, [4, 7, 2])
        }),
        draw(COLORS, "All hues", all_hues),
        draw(COLORS, "Color ramps", color_ramps),
        draw(COLORS, "24-color chart", chart),
        draw(PICTURES, "Sunset", sunset),
        draw(PICTURES, "Night shadows", night),
        draw(PICTURES, "Skin under light", |x, y, a| {
            balls(x, y, a, &SKINS, 0.28, 0.12)
        }),
        draw(PICTURES, "Shiny balls", |x, y, a| {
            balls(x, y, a, &FRUITS, 0.10, 0.55)
        }),
        draw(PICTURES, "Neon", neon),
        draw(PICTURES, "Leaves", leaves),
        draw(PICTURES, "Snow", snow),
        draw(PICTURES, "Fine detail", detail),
    ];
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    for (name, file) in [
        ("Dusk lake", "Screen\\img102.jpg"),
        ("Forest lake", "Wallpaper\\ThemeC\\img29.jpg"),
        ("Red glow", "Wallpaper\\ThemeA\\img22.jpg"),
        ("Green glow", "Wallpaper\\ThemeA\\img23.jpg"),
        ("Deep blue", "Screen\\img100.jpg"),
        ("Bright on black", "Wallpaper\\ThemeB\\img24.jpg"),
        ("Glossy orange", "Wallpaper\\ThemeB\\img27.jpg"),
        ("Soft pink", "Wallpaper\\ThemeD\\img34.jpg"),
        ("Soft gray", "Wallpaper\\ThemeD\\img35.jpg"),
    ] {
        let path = PathBuf::from(format!("{windows}\\Web\\{file}"));
        if path.is_file() {
            l.push(Screen {
                name: name.into(),
                group: PHOTOS,
                kind: Kind::Photo(path),
            });
        }
    }
    l
}

/// The pure color, over five shades of it: brightness and contrast hardly show on the
/// pure color alone.
fn pure_and_shades(x: f64, y: f64, band: usize) -> V3 {
    match y < 0.6 {
        true => from_hsv(engine::BAND_HUES[band], 1.0, 1.0),
        false => shade_rows(((x * 5.0).floor().min(4.0) + 0.5) / 5.0, 0.0, [band; 3]),
    }
}

/// A picture of the user's own.
pub fn open(path: PathBuf) -> Result<Screen, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let s = Screen {
        name: name.into_owned(),
        group: MINE,
        kind: Kind::Photo(path),
    };
    match s.pixels(8, 8) {
        Some(_) => Ok(s),
        None => Err("That file couldn't be opened as a picture".into()),
    }
}

/// Runs `f(row, pixels)` for every row, on all cores.
pub fn rows(px: &mut [u32], w: usize, f: impl Fn(usize, &mut [u32]) + Sync) {
    let h = px.len() / w.max(1);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let each = h.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (i, part) in px.chunks_mut(each * w).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (y, row) in part.chunks_mut(w).enumerate() {
                    f(i * each + y, row);
                }
            });
        }
    });
}

impl Screen {
    /// The picture as 0x00RRGGBB, before any correction. `None` if its file is unreadable.
    pub fn pixels(&self, w: usize, h: usize) -> Option<Vec<u32>> {
        let mut px = vec![0u32; w * h];
        match &self.kind {
            Kind::Bars(c) => rows(&mut px, w, |_, row| {
                for (x, p) in row.iter_mut().enumerate() {
                    *p = c[x * c.len() / w];
                }
            }),
            Kind::Drawn(f) => rows(&mut px, w, |y, row| {
                let y = (y as f64 + 0.5) / h as f64;
                for (x, p) in row.iter_mut().enumerate() {
                    *p = pack(f((x as f64 + 0.5) / w as f64, y, w as f64 / h as f64));
                }
            }),
            Kind::Photo(path) => load_photo(path, &mut px, w, h)?,
        }
        Some(px)
    }

    /// A small linear copy for the guide to look at.
    pub fn sample(&self) -> Option<Vec<V3>> {
        let px = self.pixels(192, 108)?;
        // Every fourth pixel both ways, from the middle of its cell.
        Some(
            (0..27)
                .flat_map(|y| (0..48).map(move |x| (y * 4 + 2) * 192 + x * 4 + 2))
                .map(|i| unpack(px[i]).map(engine::decode))
                .collect(),
        )
    }
}

fn load_photo(path: &std::path::Path, px: &mut [u32], w: usize, h: usize) -> Option<()> {
    static STARTED: OnceLock<bool> = OnceLock::new();
    let started = *STARTED.get_or_init(|| unsafe {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..std::mem::zeroed()
        };
        let mut token = 0;
        GdiplusStartup(&mut token, &input, std::ptr::null_mut()) == 0
    });
    if !started {
        return None;
    }
    const RGB32: i32 = 0x22009;
    unsafe {
        let (mut src, mut dst) = (std::ptr::null_mut(), std::ptr::null_mut());
        if GdipCreateBitmapFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut src) != 0 {
            return None;
        }
        let (mut sw, mut sh) = (0u32, 0u32);
        GdipGetImageWidth(src as _, &mut sw);
        GdipGetImageHeight(src as _, &mut sh);
        let (wi, hi) = (w as i32, h as i32);
        let made =
            GdipCreateBitmapFromScan0(wi, hi, wi * 4, RGB32, px.as_mut_ptr() as _, &mut dst) == 0;
        let mut ok = false;
        if made && sw > 0 && sh > 0 {
            let mut g = std::ptr::null_mut();
            if GdipGetImageGraphicsContext(dst as _, &mut g) == 0 {
                GdipSetInterpolationMode(g, 7); // High quality bicubic
                                                // Fills the screen and crops the rest.
                let k = (w as f64 / sw as f64).max(h as f64 / sh as f64);
                let (dw, dh) = ((sw as f64 * k).ceil() as i32, (sh as f64 * k).ceil() as i32);
                let (x, y) = ((wi - dw) / 2, (hi - dh) / 2);
                ok = GdipDrawImageRectI(g, src as _, x, y, dw, dh) == 0;
                GdipDeleteGraphics(g);
            }
        }
        if made {
            GdipDisposeImage(dst as _);
        }
        GdipDisposeImage(src as _);
        px.iter_mut().for_each(|p| *p &= 0xFFFFFF);
        ok.then_some(())
    }
}

// ---- drawing helpers ----

fn smooth(a: f64, b: f64, v: f64) -> f64 {
    let v = ((v - a) / (b - a)).clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

fn mix(c: &mut V3, to: V3, t: f64) {
    for i in 0..3 {
        c[i] += (to[i] - c[i]) * t;
    }
}

fn add(c: &mut V3, light: V3, t: f64) {
    for i in 0..3 {
        c[i] += light[i] * t;
    }
}

fn hash(x: i32, y: i32) -> f64 {
    let h = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263));
    let h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    (h ^ (h >> 16)) as f64 / u32::MAX as f64
}

fn noise(x: f64, y: f64) -> f64 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let (fx, fy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let row = |y| hash(ix, y) * (1.0 - fx) + hash(ix + 1, y) * fx;
    row(iy) * (1.0 - fy) + row(iy + 1) * fy
}

fn fractal(mut x: f64, mut y: f64, octaves: u32) -> f64 {
    let (mut v, mut amp) = (0.0, 0.5);
    for _ in 0..octaves {
        v += amp * noise(x, y);
        x = x * 2.03 + 17.1;
        y = y * 2.03 + 9.7;
        amp /= 2.0;
    }
    v
}

/// Which of `n` equal cells `v` (0 to 1) is in.
fn cell(v: f64, n: usize) -> usize {
    ((v * n as f64) as usize).min(n - 1)
}

// ---- test screens ----

/// Pure black, with three bars in the middle that are only just brighter.
fn black(x: f64, y: f64, _: f64) -> V3 {
    let bar = ((x - 0.35) / 0.1).floor();
    let inside = (y - 0.5).abs() < 0.16 && (0.0..3.0).contains(&bar);
    let gap = ((x - 0.35) / 0.1).fract() > 0.7;
    if inside && !gap {
        [[6.0, 12.0, 20.0][bar as usize] / 255.0; 3]
    } else {
        [0.0; 3]
    }
}

/// The full range twice, then only shadows, then only highlights.
fn smooth_gray(x: f64, y: f64, _: f64) -> V3 {
    [match cell(y, 4) {
        0 => x,
        1 => 1.0 - x,
        2 => x * 0.2,
        _ => 0.8 + x * 0.2,
    }; 3]
}

fn tinted_grays(x: f64, y: f64, _: f64) -> V3 {
    const TINTS: [V3; 7] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 0.0],
    ];
    let mut c = [[0.25, 0.5, 0.8][cell(y, 3)]; 3];
    let from_middle = |v: f64| (v.fract() - 0.5).abs();
    if from_middle(x * 7.0) <= 0.36 && from_middle(y * 3.0) <= 0.33 {
        add(&mut c, TINTS[cell(x, 7)], 0.03);
    }
    c
}

const HUES: [V3; 8] = [
    [1.0, 0.0, 0.0],
    [1.0, 0.5, 0.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 1.0, 1.0],
    [0.0, 0.0, 1.0],
    [0.5, 0.0, 1.0],
    [1.0, 0.0, 1.0],
];

fn color_ramps(x: f64, y: f64, _: f64) -> V3 {
    let (up, white) = ((x * 2.0).min(1.0), (x * 2.0 - 1.0).max(0.0));
    HUES[cell(y, 8)].map(|h| h * up + (1.0 - h) * white)
}

/// Five shades from dark to light, with the pure color in the middle.
fn shade_rows(x: f64, y: f64, hues: [usize; 3]) -> V3 {
    let (level, white) = [
        (0.35, 0.0),
        (0.65, 0.0),
        (1.0, 0.0),
        (1.0, 0.35),
        (1.0, 0.65),
    ][cell(x, 5)];
    HUES[hues[cell(y, 3)]].map(|h| h * level * (1.0 - white) + white)
}

fn all_hues(x: f64, y: f64, _: f64) -> V3 {
    let h = x * 360.0 % 360.0;
    if y < 0.5 {
        from_hsv(h, 1.0, 0.2 + 1.6 * y)
    } else {
        from_hsv(h, 1.0 - (y - 0.5) * 1.8, 1.0)
    }
}

fn chart(x: f64, y: f64, _: f64) -> V3 {
    const PATCHES: [u32; 24] = [
        0x735244, 0xC29682, 0x627A9D, 0x576C43, 0x8580B1, 0x67BDAA, 0xD67E2C, 0x505BA6, 0xC15A63,
        0x5E3C6C, 0x9DBC40, 0xE0A32E, 0x383D96, 0x469449, 0xAF363C, 0xE7C71F, 0xBB5695, 0x0885A1,
        0xF3F3F2, 0xC8C8C8, 0xA0A0A0, 0x7A7A79, 0x555555, 0x343434,
    ];
    let edge = |v: f64| (v.fract() - 0.5).abs() > 0.46;
    if edge(x * 6.0) || edge(y * 4.0) {
        return [0.1; 3];
    }
    unpack(PATCHES[cell(y, 4) * 6 + cell(x, 6)])
}

// ---- pictures ----

fn sky(x: f64, y: f64, a: f64) -> V3 {
    let mut c = [0.10, 0.13, 0.36];
    mix(&mut c, [0.45, 0.24, 0.52], smooth(0.05, 0.38, y));
    mix(&mut c, [0.96, 0.42, 0.30], smooth(0.28, 0.52, y));
    mix(&mut c, [1.00, 0.76, 0.36], smooth(0.45, 0.64, y));
    let cloud = smooth(0.45, 0.75, fractal(x * a * 2.2, y * 9.0, 6)) * smooth(0.62, 0.3, y);
    mix(&mut c, [0.98, 0.50, 0.42], cloud * 0.65);
    let r = ((x - 0.62) * a).hypot(y - 0.56);
    add(&mut c, [1.0, 0.62, 0.25], 0.55 * (-r * 7.0).exp());
    mix(&mut c, [1.0, 0.97, 0.82], smooth(0.052, 0.048, r));
    c
}

fn sunset(x: f64, y: f64, a: f64) -> V3 {
    const SEA: f64 = 0.64;
    if y < SEA {
        return sky(x, y, a);
    }
    let depth = (y - SEA) / (1.0 - SEA);
    let wave = fractal(x * a * (10.0 - 5.0 * depth), 6.0 / (depth + 0.06), 4) - 0.47;
    let mut c = sky(x + wave * 0.05, SEA - depth * 0.6 + wave * 0.12, a);
    c = c.map(|v| v * (0.72 - 0.38 * depth));
    let glint = (-((x - 0.62) * a / (0.06 + depth * 0.12)).powi(2)).exp() * smooth(0.03, 0.2, wave);
    add(&mut c, [1.0, 0.7, 0.35], glint * 0.8);
    c
}

fn night(x: f64, y: f64, a: f64) -> V3 {
    let v = 0.035 + 0.05 * y;
    let mut c = [v * 0.7, v * 0.85, v * 1.6];
    let (dx, dy) = ((x - 0.78) * a, y - 0.2);
    let r = dx.hypot(dy);
    add(&mut c, [0.30, 0.34, 0.42], (-r * 8.0).exp() * 0.7);
    if r < 0.055 {
        let m = 0.72 + 0.22 * fractal(dx * 40.0, dy * 40.0, 4);
        c = [m, m, m * 0.95];
    } else if y < 0.55 && hash((x * a * 420.0) as i32, (y * 420.0) as i32) > 0.9985 {
        c = [0.7, 0.72, 0.8];
    }
    // Six ridges, each only a little brighter than black: they separate only if the
    // shadows are right.
    for i in 0..6 {
        let i = i as f64;
        let ridge = fractal(x * a * (1.6 + i * 0.5) + i * 31.0, i * 5.3, 5) - 0.48;
        if y < 0.42 + i * 0.1 + ridge * 0.3 {
            continue;
        }
        let grain = fractal(x * a * 30.0, y * 30.0 + i * 9.0, 4) - 0.45;
        let v = 0.085 - i * 0.014 + 0.03 * grain;
        c = [v * 0.85, v, v * 1.15];
    }
    c
}

const SKINS: [u32; 8] = [
    0xF7DCC8, 0xEBC0A0, 0xD9A27E, 0xC68863, 0xA66B48, 0x855036, 0x623A28, 0x452A20,
];
const FRUITS: [u32; 8] = [
    0xD8101C, 0xFF6A00, 0xFFC800, 0x4FB81C, 0x0E7A34, 0x2438C8, 0x6A1B9A, 0xD81B78,
];

fn balls(x: f64, y: f64, a: f64, colors: &[u32; 8], backdrop: f64, shine: f64) -> V3 {
    let mut c = [backdrop + 0.12 * (1.0 - y); 3];
    let (col, row) = (cell(x, 4), cell(y, 2));
    let dx = (x * 4.0 - col as f64 - 0.5) / 4.0 * a;
    let dy = (y * 2.0 - row as f64 - 0.5) / 2.0;
    let radius = 0.19;
    let (sx, sy) = (dx - 0.03, (dy - radius * 0.93) * 4.0);
    mix(&mut c, [0.0; 3], 0.6 * (-(sx * sx + sy * sy) * 45.0).exp()); // Shadow
    let (nx, ny) = (dx / radius, dy / radius);
    let d2 = nx * nx + ny * ny;
    if d2 >= 1.0 {
        return c;
    }
    let nz = (1.0 - d2).sqrt();
    let light = (-0.5 * nx - 0.6 * ny + 0.62 * nz).max(0.0);
    let grain = fractal(
        nx * 22.0 + col as f64 * 7.0,
        ny * 22.0 + row as f64 * 13.0,
        4,
    );
    let k = (0.16 + 0.95 * light) * (0.95 + 0.1 * grain);
    let spec = (-0.28 * nx - 0.34 * ny + 0.9 * nz).max(0.0).powi(60) * shine;
    let ball = unpack(colors[row * 4 + col]).map(|v| v * k + spec);
    mix(&mut c, ball, smooth(1.0, 0.97, d2));
    c
}

fn neon(x: f64, y: f64, a: f64) -> V3 {
    const TUBES: [V3; 6] = [
        [1.0, 0.05, 0.25],
        [1.0, 0.1, 0.9],
        [0.1, 0.4, 1.0],
        [0.0, 0.95, 1.0],
        [0.1, 1.0, 0.25],
        [1.0, 0.6, 0.0],
    ];
    let wall = 0.02 + 0.025 * fractal(x * a * 24.0, y * 24.0, 4);
    let mut c = [wall, wall, wall * 1.2];
    for (i, tube) in TUBES.into_iter().enumerate() {
        let i = i as f64;
        let line = 0.13 + i * 0.148 + 0.035 * (x * a * (3.0 + i * 0.7) + i * 1.9).sin();
        let d = (y - line).abs() + 0.6 * ((x - 0.5).abs() - 0.42).max(0.0);
        let glow = 0.55 * (-d * 34.0).exp() + 0.9 * smooth(0.013, 0.006, d);
        add(&mut c, tube, glow);
        add(&mut c, [1.0; 3], 0.75 * smooth(0.006, 0.001, d));
    }
    c
}

fn leaves(x: f64, y: f64, a: f64) -> V3 {
    let mut c = [0.03, 0.06, 0.03];
    for layer in 0..5 {
        let l = layer as f64;
        let scale = 7.0 - l * 0.8;
        let (px, py) = (x * a * scale + l * 3.7, y * scale + l * 5.1);
        for oy in -1..=1 {
            for ox in -1..=1 {
                let (gx, gy) = (px.floor() as i32 + ox, py.floor() as i32 + oy);
                let (h, h2) = (hash(gx + layer * 57, gy), hash(gx, gy + layer * 91 + 13));
                let (sin, cos) = (h * std::f64::consts::TAU).sin_cos();
                let dx = px - gx as f64 - 0.2 - 0.6 * h2;
                let dy = py - gy as f64 - 0.2 - 0.6 * h;
                let (u, v) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                let half = 0.27 * (1.0 - u * u / 0.5);
                if half <= 0.0 || v.abs() > half {
                    continue;
                }
                let on_vein = v.abs() < 0.012 || ((u * 7.0 + v.abs() * 7.0) % 1.0).abs() < 0.07;
                let lit = (0.25 + 0.15 * l) * (0.75 + 0.5 * h2) * if v > 0.0 { 1.0 } else { 0.82 }
                    + if on_vein { 0.072 } else { 0.0 };
                c = [
                    (0.28 + 0.5 * h) * lit,
                    (0.72 + 0.2 * h2) * lit,
                    (0.12 + 0.12 * h2) * lit,
                ];
            }
        }
    }
    c
}

fn snow(x: f64, y: f64, a: f64) -> V3 {
    let mut c = [0.60 + 0.28 * y, 0.76 + 0.17 * y, 0.93 + 0.04 * y];
    for i in 0..4 {
        let i = i as f64;
        let hill = fractal(x * a * (1.1 + i * 0.3) + i * 19.0, i * 3.1, 4) - 0.47;
        if y < 0.32 + i * 0.17 + hill * 0.34 {
            continue;
        }
        let at = |dx: f64| fractal(x * a * 4.0 + i * 7.0 + dx, y * 7.0, 5);
        let slope = (0.55 + (at(0.0) - at(0.016)) * 22.0).clamp(0.0, 1.0);
        let v = 0.80 + 0.03 * i + 0.17 * slope;
        c = [
            v * (0.93 + 0.07 * slope),
            v * (0.96 + 0.04 * slope),
            (v * 1.03).min(1.0),
        ];
    }
    c
}

/// Rings that tighten outward, and color pairs that do so to the right.
fn detail(x: f64, y: f64, a: f64) -> V3 {
    if x < 0.5 {
        let (dx, dy) = ((x - 0.25) * a, y - 0.5);
        return [0.5 + 0.5 * ((dx * dx + dy * dy) * 620.0).cos(); 3];
    }
    let u = (x - 0.5) * 2.0;
    let row = cell(y, 6);
    let wave = 0.5 + 0.5 * (u * u * (260.0 + row as f64 * 60.0)).sin();
    let (h, k) = (HUES[(row * 3 + 1) % 8], HUES[(row * 3 + 5) % 8]);
    std::array::from_fn(|i| h[i] * wave + k[i] * (1.0 - wave))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_screen_draws_at_any_size() {
        let l = all();
        assert!(l.len() >= 31);
        for s in &l {
            for (w, h) in [(320, 180), (90, 160), (1, 1), (7, 300)] {
                let px = s.pixels(w, h).unwrap_or_else(|| panic!("{}", s.name));
                assert!(
                    px.len() == w * h && px.iter().all(|p| p >> 24 == 0),
                    "{}",
                    s.name
                );
            }
            assert_eq!(s.sample().unwrap().len(), 48 * 27);
        }
    }

    #[test]
    fn pure_colors_come_first_and_are_pure() {
        let l = all();
        let names: Vec<_> = l.iter().take(6).map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["White", "Black", "Mid gray", "Red", "Green", "Blue"]
        );
        for (s, c) in l
            .iter()
            .zip([0xFFFFFF, 0, 0x808080, 0xFF0000, 0xFF00, 0xFF])
        {
            let px = s.pixels(200, 100).unwrap();
            assert_eq!((px[0], px[20_000 - 1]), (c, c), "{}", s.name);
        }
    }

    #[test]
    fn the_guide_shows_the_pure_color_and_its_shades() {
        for (name, pure) in [
            ("Gray and its shades", 0x808080),
            ("Red and its shades", 0xFF0000),
            ("Green and its shades", 0x00FF00),
            ("Blue and its shades", 0x0000FF),
        ] {
            let s = all().into_iter().find(|s| s.name == name).unwrap();
            let px = s.pixels(200, 100).unwrap();
            assert!(px[..200 * 59].iter().all(|p| *p == pure), "{name}");
            let mut below: Vec<u32> = px[200 * 99..].to_vec();
            below.dedup();
            assert_eq!(below.len(), 5, "{name}");
        }
    }

    #[test]
    fn a_file_that_is_no_picture_is_refused() {
        assert!(open(PathBuf::from("Cargo.toml")).is_err());
        assert!(open(PathBuf::from("no such file.png")).is_err());
    }
}
