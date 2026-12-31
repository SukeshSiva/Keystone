//! The Keystone mark, drawn in code at any size. Shared with `build.rs`, which
//! embeds it in the exe, so this file must not depend on the rest of the crate.

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Style {
    /// Bare mark for the tray. `light` is the colour of the mark, not of the taskbar.
    Tray { light: bool, paused: bool },
    /// Dark mark on a light rounded tile, for the taskbar, Start menu and window.
    App,
}

const RADIUS: f32 = 0.06;
// Corner centres; the visible outline is RADIUS outside of them.
const MARK: [(f32, f32); 4] = [(0.17, 0.20), (0.83, 0.20), (0.67, 0.80), (0.33, 0.80)];

/// Signed distance to the mark in unit space, negative inside.
fn mark_distance(x: f32, y: f32) -> f32 {
    let mut d = f32::MAX;
    let mut sign = 1.0;
    let mut j = MARK.len() - 1;
    for i in 0..MARK.len() {
        let (ax, ay) = MARK[i];
        let (bx, by) = MARK[j];
        let (ex, ey) = (bx - ax, by - ay);
        let (wx, wy) = (x - ax, y - ay);
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        let (px, py) = (wx - ex * t, wy - ey * t);
        d = d.min(px * px + py * py);
        let (c1, c2, c3) = (y >= ay, y < by, ex * wy > ey * wx);
        if (c1 && c2 && c3) || (!c1 && !c2 && !c3) {
            sign = -sign;
        }
        j = i;
    }
    sign * d.sqrt() - RADIUS
}

fn tile_distance(x: f32, y: f32) -> f32 {
    let (half, r) = (0.47, 0.22);
    let qx = (x - 0.5).abs() - half + r;
    let qy = (y - 0.5).abs() - half + r;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

fn coverage(distance: f32, size: f32) -> f32 {
    (0.5 - distance * size).clamp(0.0, 1.0)
}

/// Straight-alpha RGBA, top row first.
pub fn render(size: u32, style: Style) -> Vec<u8> {
    let s = size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let x = (px as f32 + 0.5) / s;
            let y = (py as f32 + 0.5) / s;
            let rgba = match style {
                Style::Tray { light, paused } => {
                    let d = mark_distance(x, y);
                    let a = if paused {
                        let half = (0.045f32).max(0.7 / s);
                        coverage((d + half).abs() - half, s)
                    } else {
                        coverage(d, s)
                    };
                    let c = if light { 255 } else { 28 };
                    [c, c, c, (a * 255.0) as u8]
                }
                Style::App => {
                    let scale = 0.60;
                    let d = mark_distance((x - 0.5) / scale + 0.5, (y - 0.5) / scale + 0.5);
                    let mark = coverage(d * scale, s);
                    let tile = coverage(tile_distance(x, y), s);
                    let c = (246.0 + (24.0 - 246.0) * mark) as u8;
                    [c, c, c, (tile * 255.0) as u8]
                }
            };
            out.extend_from_slice(&rgba);
        }
    }
    out
}

/// What is lit under the mark: the microphone, the camera and the screen.
#[allow(dead_code)]
pub type Lights = [Option<[u8; 3]>; 3];

/// The mark with three places under it, always in the same order. One that is in use is a
/// large dot in its color, and the others are small and faint, so that the place alone tells
/// which one it is.
#[allow(dead_code)]
pub fn render_lights(size: u32, light: bool, paused: bool, lights: &Lights) -> Vec<u8> {
    const SCALE: f32 = 0.80;
    const MIDDLE: f32 = 0.30;
    const DOTS: [f32; 3] = [0.16, 0.5, 0.84];
    const DOTS_Y: f32 = 0.835;
    let s = size as f32;
    let base = if light { 255 } else { 28 };
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for i in 0..size * size {
        let x = ((i % size) as f32 + 0.5) / s;
        let y = ((i / size) as f32 + 0.5) / s;
        let d = mark_distance((x - 0.5) / SCALE + 0.5, (y - MIDDLE) / SCALE + 0.5) * SCALE;
        let mark = if paused {
            let half = (0.045f32).max(0.7 / s) * 0.9;
            coverage((d + half).abs() - half, s)
        } else {
            coverage(d, s)
        };
        let (mut color, mut alpha) = ([base; 3], mark);
        for (at, lit) in DOTS.into_iter().zip(lights) {
            let far = ((x - at).powi(2) + (y - DOTS_Y).powi(2)).sqrt();
            let (radius, c, strength) = match lit {
                Some(c) => (0.155, *c, 1.0),
                None => (0.075, [base; 3], 0.4),
            };
            let a = coverage(far - radius, s) * strength;
            if a > alpha {
                (color, alpha) = (c, a);
            }
        }
        out.extend(color);
        out.push((alpha * 255.0).round() as u8);
    }
    out
}

/// Encodes the app icon as a multi-size .ico file.
#[allow(dead_code)]
pub fn app_ico() -> Vec<u8> {
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 256];
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&n| {
            let rgba = render(n, Style::App);
            let mask_stride = n.div_ceil(32) * 4;
            let mut dib = Vec::new();
            dib.extend_from_slice(&40u32.to_le_bytes());
            dib.extend_from_slice(&(n as i32).to_le_bytes());
            dib.extend_from_slice(&(n as i32 * 2).to_le_bytes());
            dib.extend_from_slice(&1u16.to_le_bytes());
            dib.extend_from_slice(&32u16.to_le_bytes());
            dib.extend_from_slice(&[0u8; 24]);
            for row in rgba.chunks_exact((n * 4) as usize).rev() {
                for p in row.chunks_exact(4) {
                    dib.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
                }
            }
            dib.resize(dib.len() + (mask_stride * n) as usize, 0);
            dib
        })
        .collect();

    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len();
    for (&n, img) in sizes.iter().zip(&images) {
        let b = if n >= 256 { 0 } else { n as u8 };
        ico.extend_from_slice(&[b, b, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&(img.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += img.len();
    }
    for img in images {
        ico.extend_from_slice(&img);
    }
    ico
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLORS: [[u8; 3]; 3] = [[48, 209, 88], [255, 149, 0], [50, 155, 255]];

    fn lit(which: &[usize]) -> Lights {
        [0, 1, 2].map(|i| which.contains(&i).then_some(COLORS[i]))
    }

    #[test]
    fn each_light_has_its_own_place() {
        for size in [16, 20, 24, 32] {
            for which in [&[0][..], &[1], &[2], &[0, 2], &[0, 1, 2]] {
                let image = render_lights(size, true, false, &lit(which));
                for (i, color) in COLORS.iter().enumerate() {
                    let of = image.chunks(4).enumerate();
                    let of = of.filter(|(_, p)| p[..3] == *color && p[3] > 128);
                    let places: Vec<_> = of.map(|(n, _)| n as u32 % size * 3 / size).collect();
                    assert_eq!(places.is_empty(), !which.contains(&i), "{size} {which:?}");
                    assert!(places.iter().all(|p| *p == i as u32), "{size} {which:?}");
                    let least = (size * size) as usize / 20;
                    assert!(
                        places.is_empty() || places.len() >= least,
                        "{size}: too small"
                    );
                }
            }
        }
    }

    /// Writes all looks to a picture: `KEYSTONE_LOOK=file.bmp cargo test zz_looks -- --ignored`
    #[test]
    #[ignore]
    fn zz_looks() {
        const ZOOM: usize = 6;
        let (w, h) = (7 * 40 * ZOOM, 4 * 40 * ZOOM);
        let mut out = vec![0u8; w * h * 4];
        let sets = [
            vec![],
            vec![0],
            vec![1],
            vec![2],
            vec![0, 1],
            vec![0, 2],
            vec![0, 1, 2],
        ];
        for (row, (size, light, paused)) in [
            (16, true, false),
            (20, false, false),
            (20, true, true),
            (32, true, false),
        ]
        .into_iter()
        .enumerate()
        {
            for (column, set) in sets.iter().enumerate() {
                let image = match set.is_empty() {
                    true => render(size, Style::Tray { light, paused }),
                    false => render_lights(size, light, paused, &lit(set)),
                };
                let size = size as usize;
                let back = if light { 32.0 } else { 238.0 };
                for y in 0..40 * ZOOM {
                    for x in 0..40 * ZOOM {
                        let (px, py) = ((x / ZOOM).wrapping_sub(4), (y / ZOOM).wrapping_sub(4));
                        let p = match px < size && py < size {
                            true => &image[(py * size + px) * 4..][..4],
                            false => &[0; 4],
                        };
                        let a = p[3] as f32 / 255.0;
                        let to = ((row * 40 * ZOOM + y) * w + column * 40 * ZOOM + x) * 4;
                        for c in 0..3 {
                            out[to + 2 - c] = (p[c] as f32 * a + back * (1.0 - a)) as u8;
                        }
                    }
                }
            }
        }
        let mut file = b"BM".to_vec();
        for n in [
            54 + out.len() as i32,
            0,
            54,
            40,
            w as i32,
            -(h as i32),
            1 | 32 << 16,
        ] {
            file.extend(n.to_le_bytes());
        }
        file.extend([0; 24]);
        file.extend(out);
        std::fs::write(std::env::var("KEYSTONE_LOOK").unwrap(), file).unwrap();
    }
}
