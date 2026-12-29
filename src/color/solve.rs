//! Works out the one setting that comes closest, to the eye, to what was chosen on
//! each test.

use super::engine::{self, Settings, COUNT, PARAMS, SRGB_LIMIT, V3};
use super::panel::Eye;

/// A slider left alone on a test says less than one that was set there.
const LEFT_ALONE: f64 = 0.5;
/// A light pull to the first guess, for sliders the tests cannot tell apart.
const HOLD: f64 = 0.02;

/// What was chosen on one test.
#[derive(Clone)]
pub struct Choice {
    pub picture: Vec<V3>,
    pub settings: Settings,
    /// The sliders that were set on it.
    pub moved: Vec<usize>,
    /// How far off it still looked, in visible steps.
    pub off: f64,
}

/// One monitor's settings as fast tables: picture color in, visible color (Lab) out.
struct Look<'a> {
    eye: &'a Eye,
    mix: engine::M3,
    curve: [Vec<f64>; 3],
}

impl<'a> Look<'a> {
    fn new(s: &Settings, eye: &'a Eye) -> Self {
        Self {
            eye,
            mix: engine::matrix(s, eye.reported.as_ref()),
            curve: std::array::from_fn(|c| {
                (0..=1024)
                    .map(|i| engine::decode(engine::curve(s, c, i as f64 / 1024.0)))
                    .collect()
            }),
        }
    }

    fn see(&self, linear: &[V3]) -> Vec<V3> {
        linear
            .iter()
            .map(|&p| {
                let mixed = engine::apply(&self.mix, p);
                let v: V3 = std::array::from_fn(|c| {
                    let x = engine::encode(mixed[c]) * 1024.0;
                    let n = (x as usize).min(1023);
                    let t = &self.curve[c];
                    t[n] + (t[n + 1] - t[n]) * (x - n as f64)
                });
                self.eye.lab(v)
            })
            .collect()
    }
}

/// The difference `b - a` in visible steps (CIE94): the eye is strict about tint near
/// gray and forgiving in vivid colors.
fn visible(eye: &Eye, at: &[V3], a: &[V3], b: &[V3]) -> Vec<V3> {
    at.iter()
        .zip(a.iter().zip(b))
        .map(|(at, (a, b))| {
            let clear = eye.clear(at[0]);
            let d: V3 = std::array::from_fn(|i| (b[i] - a[i]) * clear);
            let c = at[1].hypot(at[2]);
            if c < 1e-6 {
                return d;
            }
            [
                d[0],
                (at[1] * d[1] + at[2] * d[2]) / c / (1.0 + 0.045 * c),
                (at[1] * d[2] - at[2] * d[1]) / c / (1.0 + 0.015 * c),
            ]
        })
        .collect()
}

fn dot(a: &[V3], b: &[V3]) -> f64 {
    let sum: f64 = a
        .iter()
        .zip(b)
        .map(|(a, b)| a[0] * b[0] + a[1] * b[1] + a[2] * b[2])
        .sum();
    sum / a.len() as f64
}

/// The look a little below and above one slider's value, and how far apart they are.
fn nudged<'a>(s: &Settings, i: usize, eye: &'a Eye) -> ([Look<'a>; 2], f64) {
    let step = (PARAMS[i].max - PARAMS[i].min) * 0.01;
    let (mut low, mut high) = (*s, *s);
    low.set(i, s[i] - step);
    high.set(i, s[i] + step);
    let looks = [Look::new(&low, eye), Look::new(&high, eye)];
    (looks, high[i] - low[i])
}

/// Each answer says "with these sliders, this picture looked right". Finds the sliders that
/// come closest to how all of the pictures looked, and trusts the best matches most.
pub fn solve(start: &Settings, choices: &[Choice], eye: &Eye) -> Settings {
    let Some(last) = choices.last() else {
        return *start;
    };
    let mut x = *start;
    x.set(SRGB_LIMIT, last.settings[SRGB_LIMIT]);
    let active: Vec<usize> = (0..COUNT)
        .filter(|&i| i != SRGB_LIMIT)
        .filter(|&i| {
            choices
                .iter()
                .any(|c| (c.settings[i] - start[i]).abs() > 0.05)
        })
        .collect();
    if active.is_empty() {
        return x;
    }

    // [test][slider]: mean squared visible change for one unit of that slider.
    let now = Look::new(&last.settings, eye);
    let seen: Vec<_> = choices.iter().map(|c| now.see(&c.picture)).collect();
    let mut sens = vec![vec![0.0; COUNT]; choices.len()];
    for k in (0..COUNT).filter(|&k| k != SRGB_LIMIT) {
        let ([low, high], width) = nudged(&last.settings, k, eye);
        for (i, c) in choices.iter().enumerate() {
            let v = visible(eye, &seen[i], &low.see(&c.picture), &high.see(&c.picture));
            sens[i][k] = dot(&v, &v) / (width * width);
        }
    }
    // The closer it looked, the more it says: by the square, as for any measurement.
    let trust = |c: &Choice| 1.0 / (c.off.powi(2) + eye.blur.powi(2));
    let w: Vec<f64> = choices.iter().map(trust).collect();

    // First guess: each slider alone, weighted by how visibly it changes each test.
    let mut guess = Vec::new();
    let mut scale = Vec::new();
    for &k in &active {
        let (mut sum, mut total) = (0.0, 0.0);
        for (i, c) in choices.iter().enumerate() {
            let say = if c.moved.contains(&k) {
                1.0
            } else {
                LEFT_ALONE
            };
            let v = w[i] * say * (sens[i][k] + 1e-12);
            sum += v * c.settings[k];
            total += v;
        }
        x.set(k, sum / total);
        guess.push(sum / total);
        scale.push(total);
    }

    // Then all together, so sliders that trade off against each other, such as contrast and
    // shadows, end up as a pair that works.
    let whole: Vec<_> = choices
        .iter()
        .map(|c| Look::new(&c.settings, eye).see(&c.picture))
        .collect();
    let cost = |v: &Settings| -> f64 {
        let look = Look::new(v, eye);
        let mut sum = 0.0;
        for (i, c) in choices.iter().enumerate() {
            let missed = visible(eye, &whole[i], &look.see(&c.picture), &whole[i]);
            sum += w[i] * dot(&missed, &missed);
        }
        for (j, &k) in active.iter().enumerate() {
            sum += HOLD * scale[j] * (v[k] - guess[j]).powi(2);
        }
        sum
    };

    let n = active.len();
    let mut best = cost(&x);
    for _ in 0..6 {
        let mut a = vec![vec![0.0; n + 1]; n];
        let look = Look::new(&x, eye);
        let steps: Vec<_> = active.iter().map(|&k| nudged(&x, k, eye)).collect();
        for (i, c) in choices.iter().enumerate() {
            let now = look.see(&c.picture);
            let missed = visible(eye, &whole[i], &now, &whole[i]);
            let push: Vec<_> = steps
                .iter()
                .map(|([low, high], width)| {
                    let v = visible(eye, &whole[i], &low.see(&c.picture), &high.see(&c.picture));
                    (v, *width)
                })
                .collect();
            for j in 0..n {
                for k in 0..n {
                    a[j][k] += w[i] * dot(&push[j].0, &push[k].0) / (push[j].1 * push[k].1);
                }
                a[j][n] += w[i] * dot(&push[j].0, &missed) / push[j].1;
            }
        }
        for j in 0..n {
            a[j][j] += HOLD * scale[j] + 1e-15;
            a[j][n] -= HOLD * scale[j] * (x[active[j]] - guess[j]);
        }
        let step = eliminate(a);
        let better = [1.0, 0.5, 0.25, 0.125, 0.0625]
            .into_iter()
            .find_map(|part| {
                let mut t = x;
                for (j, &k) in active.iter().enumerate() {
                    t.set(k, x[k] + step[j] * part);
                }
                let c = cost(&t);
                (c < best * (1.0 - 1e-6)).then_some((t, c))
            });
        match better {
            Some(b) => (x, best) = b,
            None => break,
        }
    }
    for &k in &active {
        x.set(k, (x[k] * 10.0).round() / 10.0);
    }
    x
}

/// Solves linear equations given as rows with their right side in the last column.
fn eliminate(mut a: Vec<Vec<f64>>) -> Vec<f64> {
    let n = a.len();
    for c in 0..n {
        let p = (c..n).fold(c, |p, r| if a[r][c].abs() > a[p][c].abs() { r } else { p });
        a.swap(c, p);
        let pivot = a[c].clone();
        for (r, row) in a.iter_mut().enumerate() {
            if r != c {
                let f = row[c] / pivot[c];
                for k in c..=n {
                    row[k] -= f * pivot[k];
                }
            }
        }
    }
    (0..n).map(|c| a[c][n] / a[c][c]).collect()
}

#[cfg(test)]
mod tests {
    use super::super::engine::{CONTRAST, SATURATION, WHITE_RGB};
    use super::*;

    fn picture(name: &str) -> Vec<V3> {
        let all = super::super::screens::all();
        all.iter()
            .find(|s| s.name == name)
            .unwrap()
            .sample()
            .unwrap()
    }

    /// How far off the answers of a test looked.
    fn rated(mut c: Choice, off: f64) -> Choice {
        c.off = off;
        c
    }

    fn choose(name: &str, base: &Settings, set: &[(usize, f64)]) -> Choice {
        let mut settings = *base;
        set.iter().for_each(|&(k, v)| settings.set(k, v));
        Choice {
            picture: picture(name),
            settings,
            moved: set.iter().map(|&(k, _)| k).collect(),
            off: 1.0,
        }
    }

    #[test]
    fn solves_equations() {
        let x = eliminate(vec![vec![0.0, 2.0, 4.0], vec![3.0, 1.0, 5.0]]);
        assert!((x[0] - 1.0).abs() < 1e-12 && (x[1] - 2.0).abs() < 1e-12);
    }

    #[test]
    fn nothing_moved_means_nothing_changes() {
        let s = Settings::default();
        assert_eq!(solve(&s, &[], &Eye::default()), s);
        assert_eq!(solve(&s, &[choose("White", &s, &[])], &Eye::default()), s);
    }

    #[test]
    fn agreement_is_kept() {
        let s = Settings::default();
        let set = [(CONTRAST, 85.0), (SATURATION, 80.0)];
        let l = ["Sunset", "Skin tones", "Snow"].map(|n| choose(n, &s, &set));
        let x = solve(&s, &l, &Eye::default());
        assert!((x[CONTRAST] - 85.0).abs() < 0.2 && (x[SATURATION] - 80.0).abs() < 0.2);
    }

    #[test]
    fn disagreement_lands_between_and_leans_to_the_test_that_shows_it() {
        let s = Settings::default();
        // Gray says nothing about saturation, vivid colors a lot.
        let l = [
            choose("Mid gray", &s, &[(SATURATION, 60.0)]),
            choose("Strong colors", &s, &[(SATURATION, 90.0)]),
            choose("Sunset", &s, &[(SATURATION, 80.0)]),
        ];
        let x = solve(&s, &l, &Eye::default())[SATURATION];
        assert!(x > 80.0 && x < 90.0, "{x}");
    }

    #[test]
    fn a_closer_match_counts_more() {
        let s = Settings::default();
        let at = |good: f64, bad: f64| {
            let a = rated(choose("Sunset", &s, &[(CONTRAST, 90.0)]), good);
            let b = rated(choose("Sunset", &s, &[(CONTRAST, 120.0)]), bad);
            solve(&s, &[a, b], &Eye::default())[CONTRAST]
        };
        let (even, first) = (at(1.0, 1.0), at(1.0, 6.0));
        assert!((100.0..110.0).contains(&even), "{even}");
        assert!((90.0..92.0).contains(&first), "{first}");
        assert!(at(6.0, 1.0) > 118.0);
    }

    #[test]
    fn a_white_set_on_white_survives_the_other_tests() {
        let s = Settings::default();
        let white = choose("White", &s, &[(WHITE_RGB, 92.0)]);
        let later = choose("Red", &white.settings, &[(SATURATION, 95.0)]);
        let x = solve(&s, &[white, later], &Eye::default());
        assert!((x[WHITE_RGB] - 92.0).abs() < 1.0, "{}", x[WHITE_RGB]);
    }
}
