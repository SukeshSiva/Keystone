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

/// The mark, smaller, with a glow around it that is split between one to three colors.
#[allow(dead_code)]
pub fn render_glow(size: u32, light: bool, paused: bool, colors: &[[u8; 3]]) -> Vec<u8> {
    const SCALE: f32 = 0.48;
    /// The part at the edge of the icon where the glow fades out.
    const FADE: f32 = 0.33;
    /// Where it ends. A bit outside of the icon, or its last pixels would be too faint to see.
    const END: f32 = 0.54;
    let s = size as f32;
    let part = |dx: f32, dy: f32| {
        let turn = std::f32::consts::TAU;
        // From the bottom middle, clockwise. With three, the last is at the bottom.
        let from = if colors.len() == 3 { turn / 6.0 } else { 0.0 };
        let angle = ((-dx).atan2(dy) - from).rem_euclid(turn);
        let at = angle / turn * colors.len() as f32;
        colors[(at as usize).min(colors.len() - 1)]
    };
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for i in 0..size * size {
        let (mut color, mut alpha) = ([0.0; 3], 0.0);
        // Sixteen points in each pixel keep the lines between the colors smooth.
        for n in 0..16 {
            let x = ((i % size) as f32 + (n % 4) as f32 / 4.0 + 0.125) / s - 0.5;
            let y = ((i / size) as f32 + (n / 4) as f32 / 4.0 + 0.125) / s - 0.5;
            let d = mark_distance(x / SCALE + 0.5, y / SCALE + 0.5) * SCALE;
            let mark = match paused {
                true => {
                    let half = (0.045f32).max(0.7 / s) * 0.8;
                    (d + half).abs() <= half
                }
                false => d <= 0.0,
            };
            let (c, a) = match mark {
                true => ([if light { 255 } else { 28 }; 3], 1.0),
                // Reaches all sides of the icon, which is as large as Windows lets it be.
                // Most of the fading is far out, so that it can be seen from far away.
                false => {
                    let far = (x.abs().powf(2.4) + y.abs().powf(2.4)).powf(1.0 / 2.4);
                    let near = ((END - far) / FADE).clamp(0.0, 1.0);
                    // Light is brighter close to where it comes from.
                    let hot = 0.4 * (1.0 - d / 0.09).clamp(0.0, 1.0);
                    let c = part(x, y).map(|c| (c as f32 + (255.0 - c as f32) * hot) as u8);
                    (c, 1.0 - (1.0 - near).powi(2))
                }
            };
            for (sum, c) in color.iter_mut().zip(c) {
                *sum += c as f32 * a;
            }
            alpha += a;
        }
        out.extend(color.map(|c| (c / f32::max(alpha, 0.001)).round() as u8));
        out.push((alpha / 16.0 * 255.0).round() as u8);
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

    #[test]
    fn the_glow_is_split_evenly() {
        for count in 1..=3 {
            let image = render_glow(64, true, false, &COLORS[..count]);
            let of = |c: [u8; 3]| image.chunks(4).filter(|p| p[..3] == c && p[3] > 0).count();
            let each: Vec<_> = COLORS[..count].iter().map(|c| of(*c)).collect();
            let (least, most) = (each.iter().min().unwrap(), each.iter().max().unwrap());
            assert!(*least > 300 && most - least < most / 3, "{each:?}");
            assert_eq!(image[3], 0, "the corner is clear");
            // It can be seen up to the last pixel on every side.
            for (x, y) in [(32, 0), (32, 63), (0, 32), (63, 32)] {
                assert!(image[(y * 64 + x) * 4 + 3] > 50, "nothing at {x}, {y}");
            }
            let strong = image.chunks(4).filter(|p| p[3] > 128).count();
            assert!(
                strong > 64 * 64 * 2 / 5,
                "only {strong} can be seen from afar"
            );
        }
        // The microphone is on the left, and the screen on the right.
        let two = render_glow(64, true, false, &[COLORS[0], COLORS[2]]);
        let at = |x: usize| &two[(32 * 64 + x) * 4..][..3];
        assert_eq!((at(6), at(57)), (&COLORS[0][..], &COLORS[2][..]));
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
            (20, true, false),
            (20, false, false),
            (20, true, true),
            (32, true, false),
        ]
        .into_iter()
        .enumerate()
        {
            for (column, set) in sets.iter().enumerate() {
                let colors: Vec<_> = set.iter().map(|i| COLORS[*i]).collect();
                let image = match colors.is_empty() {
                    true => render(size, Style::Tray { light, paused }),
                    false => render_glow(size, light, paused, &colors),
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
