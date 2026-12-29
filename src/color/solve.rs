//! Works out the one setting that comes closest, to the eye, to what was chosen on
//! each test.

use super::engine::{self, Settings, COUNT, PARAMS, SRGB_LIMIT, V3};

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
}

type Reported<'a> = Option<&'a [f64; 8]>;

/// One monitor's settings as fast tables: picture color in, visible color (Lab) out.
struct Look {
    mix: engine::M3,
    curve: [Vec<f64>; 3],
}

impl Look {
    fn new(s: &Settings, reported: Reported) -> Self {
        Self {
            mix: engine::matrix(s, reported),
            curve: std::array::from_fn(|c| {
                (0..=1024)
                    .map(|i| engine::decode(engine::curve(s, c, i as f64 / 1024.0)))
                    .collect()
            }),
        }
    }

    fn see(&self, linear: &[V3]) -> Vec<V3> {
        let f = |t: f64| {
            if t > 0.008856 {
                t.cbrt()
            } else {
                7.787 * t + 16.0 / 116.0
            }
        };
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
                let fx = f((0.4124 * v[0] + 0.3576 * v[1] + 0.1805 * v[2]) / 0.9505);
                let fy = f(0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]);
                let fz = f((0.0193 * v[0] + 0.1192 * v[1] + 0.9505 * v[2]) / 1.089);
                [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
            })
            .collect()
    }
}

/// The difference `b - a` in visible steps (CIE94): the eye is strict about tint near
/// gray and forgiving in vivid colors.
fn visible(at: &[V3], a: &[V3], b: &[V3]) -> Vec<V3> {
    at.iter()
        .zip(a.iter().zip(b))
        .map(|(at, (a, b))| {
            let d: V3 = std::array::from_fn(|i| b[i] - a[i]);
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
fn nudged(s: &Settings, i: usize, reported: Reported) -> ([Look; 2], f64) {
    let step = (PARAMS[i].max - PARAMS[i].min) * 0.01;
    let (mut low, mut high) = (*s, *s);
    low.set(i, s[i] - step);
    high.set(i, s[i] + step);
    let looks = [Look::new(&low, reported), Look::new(&high, reported)];
    (looks, high[i] - low[i])
}

/// Every test gets the same total say, spent on the sliders it actually shows. One that
/// shows next to nothing is not blown up.
fn balance(sensitivity: &[Vec<f64>]) -> Vec<f64> {
    let top = |k: usize| sensitivity.iter().map(|s| s[k]).fold(0.0, f64::max);
    let tops: Vec<f64> = (0..COUNT).map(top).collect();
    sensitivity
        .iter()
        .map(|s| {
            let total: f64 = s
                .iter()
                .zip(&tops)
                .filter(|(_, &top)| top > 1e-12)
                .map(|(v, top)| v / top)
                .sum();
            1.0 / total.max(1.0)
        })
        .collect()
}

pub fn solve(start: &Settings, choices: &[Choice], reported: Reported) -> Settings {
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
    let now = Look::new(&last.settings, reported);
    let seen: Vec<_> = choices.iter().map(|c| now.see(&c.picture)).collect();
    let mut sens = vec![vec![0.0; COUNT]; choices.len()];
    for k in (0..COUNT).filter(|&k| k != SRGB_LIMIT) {
        let ([low, high], width) = nudged(&last.settings, k, reported);
        for (i, c) in choices.iter().enumerate() {
            let v = visible(&seen[i], &low.see(&c.picture), &high.see(&c.picture));
            sens[i][k] = dot(&v, &v) / (width * width);
        }
    }
    let w = balance(&sens);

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

    // Then all together, so sliders that trade off against each other end up as a pair
    // that works. Each test speaks twice: in full about the sliders set on it, and more
    // quietly about how it looked as a whole.
    let whole: Vec<_> = choices
        .iter()
        .map(|c| Look::new(&c.settings, reported).see(&c.picture))
        .collect();
    let goals = |v: &Settings| -> Vec<Option<Vec<V3>>> {
        choices
            .iter()
            .map(|c| {
                let mut mine = *v;
                c.moved.iter().for_each(|&k| mine.set(k, c.settings[k]));
                (!c.moved.is_empty()).then(|| Look::new(&mine, reported).see(&c.picture))
            })
            .collect()
    };
    let cost = |v: &Settings| -> f64 {
        let look = Look::new(v, reported);
        let mut sum = 0.0;
        for (i, goal) in goals(v).iter().enumerate() {
            let now = look.see(&choices[i].picture);
            if let Some(goal) = goal {
                let e = visible(&whole[i], &now, goal);
                sum += w[i] * dot(&e, &e);
            }
            let f = visible(&whole[i], &now, &whole[i]);
            sum += LEFT_ALONE * w[i] * dot(&f, &f);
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
        let look = Look::new(&x, reported);
        let steps: Vec<_> = active.iter().map(|&k| nudged(&x, k, reported)).collect();
        for (i, goal) in goals(&x).iter().enumerate() {
            let c = &choices[i];
            let now = look.see(&c.picture);
            let missed = visible(&whole[i], &now, &whole[i]);
            let error = goal.as_ref().map(|g| visible(&whole[i], &now, g));
            let push: Vec<_> = steps
                .iter()
                .map(|([low, high], width)| {
                    let v = visible(&whole[i], &low.see(&c.picture), &high.see(&c.picture));
                    (v, *width)
                })
                .collect();
            let mine: Vec<bool> = active.iter().map(|k| c.moved.contains(k)).collect();
            for j in 0..n {
                for k in 0..n {
                    let say = LEFT_ALONE + f64::from(u8::from(mine[j] && mine[k]));
                    a[j][k] += w[i] * say * dot(&push[j].0, &push[k].0) / (push[j].1 * push[k].1);
                }
                let own = match &error {
                    Some(e) if mine[j] => dot(&push[j].0, e),
                    _ => 0.0,
                };
                a[j][n] += w[i] * (LEFT_ALONE * dot(&push[j].0, &missed) + own) / push[j].1;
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

    fn choose(name: &str, base: &Settings, set: &[(usize, f64)]) -> Choice {
        let mut settings = *base;
        set.iter().for_each(|&(k, v)| settings.set(k, v));
        Choice {
            picture: picture(name),
            settings,
            moved: set.iter().map(|&(k, _)| k).collect(),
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
        assert_eq!(solve(&s, &[], None), s);
        assert_eq!(solve(&s, &[choose("White", &s, &[])], None), s);
    }

    #[test]
    fn agreement_is_kept() {
        let s = Settings::default();
        let set = [(CONTRAST, 85.0), (SATURATION, 80.0)];
        let l = ["Sunset", "Skin tones", "Snow"].map(|n| choose(n, &s, &set));
        let x = solve(&s, &l, None);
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
        let x = solve(&s, &l, None)[SATURATION];
        assert!(x > 80.0 && x < 90.0, "{x}");
    }

    #[test]
    fn a_white_set_on_white_survives_the_other_tests() {
        let s = Settings::default();
        let white = choose("White", &s, &[(WHITE_RGB, 92.0)]);
        let later = choose("Red", &white.settings, &[(SATURATION, 95.0)]);
        let x = solve(&s, &[white, later], None);
        assert!((x[WHITE_RGB] - 92.0).abs() < 1.0, "{}", x[WHITE_RGB]);
    }
}
