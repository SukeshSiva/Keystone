//! The guided match: one monitor is matched to another, one plain question at a time.

use super::engine::{self, Settings, BAND, COUNT};
use super::panel::Eye;
use super::screens::Screen;
use super::solve::{solve, Choice};

/// A slider as the guide shows it, with what its two ends mean.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Knob {
    /// The monitor's own brightness.
    Backlight,
    /// Red against blue, for the three sliders starting here.
    Warmth(usize),
    /// Green against red and blue.
    Green(usize),
    Slider(usize),
}

/// How close the two monitors look, as the user sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rating {
    Same,
    VeryClose,
    BitOff,
    FarOff,
}

impl Rating {
    pub const ALL: [(Self, &str); 4] = [
        (Self::Same, "The same"),
        (Self::VeryClose, "Very close"),
        (Self::BitOff, "A bit off"),
        (Self::FarOff, "Far off"),
    ];

    /// Roughly how many visible steps that is.
    fn off(self) -> f64 {
        match self {
            Self::Same => 1.0,
            Self::VeryClose => 1.7,
            Self::BitOff => 3.0,
            Self::FarOff => 6.0,
        }
    }
}

pub struct Step {
    pub screen: &'static str,
    pub title: &'static str,
    pub question: &'static str,
    pub knobs: &'static [(Knob, &'static str, &'static str, &'static str)],
}

const fn hue(band: usize) -> Knob {
    Knob::Slider(BAND + band * 3)
}
const fn strength(band: usize) -> Knob {
    Knob::Slider(BAND + band * 3 + 1)
}

/// Of the picture. The monitor's own is set on white, and would change that again.
const BRIGHTNESS: (Knob, &str, &str, &str) = (
    Knob::Slider(engine::MIDTONES),
    "Brightness",
    "Darker",
    "Lighter",
);
const CONTRAST: (Knob, &str, &str, &str) = (
    Knob::Slider(engine::CONTRAST),
    "Contrast",
    "Flatter",
    "Punchier",
);

const PICTURE_KNOBS: &[(Knob, &str, &str, &str)] = &[
    BRIGHTNESS,
    CONTRAST,
    (
        Knob::Slider(engine::SHADOWS),
        "Shadows",
        "Darker",
        "Lighter",
    ),
    (
        Knob::Slider(engine::SATURATION),
        "Color",
        "Paler",
        "Stronger",
    ),
    (Knob::Warmth(engine::GRAY_RGB), "Tint", "Cooler", "Warmer"),
];

/// The tests with pure colors come first, because they say the most. White is before the
/// others, because it changes all of them.
pub const STEPS: [Step; 10] = [
    Step {
        screen: "White",
        title: "White",
        question: "Do both whites look the same?",
        knobs: &[
            (Knob::Backlight, "Brightness", "Dimmer", "Brighter"),
            (
                Knob::Warmth(engine::WHITE_RGB),
                "Blue or orange",
                "Bluer",
                "More orange",
            ),
            (
                Knob::Green(engine::WHITE_RGB),
                "Pink or green",
                "Pinker",
                "Greener",
            ),
        ],
    },
    Step {
        screen: "Black",
        title: "Black",
        question: "Can you see the same faint bars in the middle of both?",
        knobs: &[
            (
                Knob::Slider(engine::BLACKS),
                "Faint bars",
                "Hide them",
                "Show them",
            ),
            (
                Knob::Slider(engine::BLACK_POINT),
                "Black itself",
                "Deeper",
                "Lifted",
            ),
            BRIGHTNESS,
            CONTRAST,
        ],
    },
    Step {
        screen: "Gray and its shades",
        title: "Gray",
        question: "Do all the grays look the same?",
        knobs: &[
            BRIGHTNESS,
            CONTRAST,
            (
                Knob::Warmth(engine::GRAY_RGB),
                "Blue or orange",
                "Bluer",
                "More orange",
            ),
            (
                Knob::Green(engine::GRAY_RGB),
                "Pink or green",
                "Pinker",
                "Greener",
            ),
        ],
    },
    Step {
        screen: "Red and its shades",
        title: "Red",
        question: "Do all the reds look the same?",
        knobs: &[
            (hue(0), "Shade", "Toward pink", "Toward orange"),
            (strength(0), "Strength", "Paler", "Stronger"),
            BRIGHTNESS,
            CONTRAST,
        ],
    },
    Step {
        screen: "Green and its shades",
        title: "Green",
        question: "Do all the greens look the same?",
        knobs: &[
            (hue(3), "Shade", "Toward yellow", "Toward aqua"),
            (strength(3), "Strength", "Paler", "Stronger"),
            BRIGHTNESS,
            CONTRAST,
        ],
    },
    Step {
        screen: "Blue and its shades",
        title: "Blue",
        question: "Do all the blues look the same?",
        knobs: &[
            (hue(5), "Shade", "Toward aqua", "Toward purple"),
            (strength(5), "Strength", "Paler", "Stronger"),
            BRIGHTNESS,
            CONTRAST,
        ],
    },
    Step {
        screen: "Skin tones",
        title: "Skin",
        question: "Do the skin colors look the same?",
        knobs: PICTURE_KNOBS,
    },
    Step {
        screen: "Sunset",
        title: "Sunset",
        question: "Do both pictures look the same?",
        knobs: PICTURE_KNOBS,
    },
    Step {
        screen: "Night shadows",
        title: "Night",
        question: "Can you see the same hills in the dark?",
        knobs: PICTURE_KNOBS,
    },
    Step {
        screen: "Forest lake",
        title: "Photo",
        question: "Do both photos look the same?",
        knobs: PICTURE_KNOBS,
    },
];

/// How many of the steps are pure colors. The rest are the optional picture check.
pub const PURE_STEPS: usize = 6;

pub struct Guide {
    pub reference: String,
    pub target: String,
    pub step: usize,
    /// The target's sliders before the guide, as the guide began with them, and before
    /// the current step.
    pub start: Settings,
    pub first: Settings,
    before: Settings,
    choices: Vec<(usize, Choice)>,
}

impl Guide {
    pub fn new(reference: String, target: String, start: Settings, first: Settings) -> Self {
        Self {
            reference,
            target,
            step: 0,
            start,
            first,
            before: first,
            choices: Vec::new(),
        }
    }

    pub fn current(&self) -> &'static Step {
        &STEPS[self.step]
    }

    /// Notes what was chosen on this step and goes to the next. Returns whether there is one.
    pub fn next(&mut self, screen: &Screen, now: &Settings, rating: Rating) -> bool {
        self.choices.retain(|(step, _)| *step < self.step);
        if let Some(picture) = screen.sample() {
            let moved = (0..COUNT)
                .filter(|&i| (now[i] - self.before[i]).abs() > 0.05)
                .collect();
            let choice = Choice {
                picture,
                settings: *now,
                moved,
                off: rating.off(),
            };
            self.choices.push((self.step, choice));
        }
        self.before = *now;
        self.step += 1;
        self.step < STEPS.len()
    }

    /// Goes to the step before, with the sliders as they were left there.
    pub fn back(&mut self) {
        self.step = self.step.saturating_sub(1);
        self.choices.retain(|(step, _)| *step < self.step);
        self.before = self.choices.last().map_or(self.first, |(_, c)| c.settings);
    }

    /// The settings that suit all steps best.
    pub fn result(&self, now: &Settings, eye: &Eye) -> Settings {
        let choices: Vec<Choice> = self.choices.iter().map(|(_, c)| c.clone()).collect();
        let times = |i: usize| choices.iter().filter(|c| c.moved.contains(&i)).count();
        if (0..COUNT).all(|i| times(i) <= 1) {
            return *now;
        }
        // All of it belongs together: taking only some of the sliders from here would undo
        // what the others make up for.
        solve(&self.first, &choices, eye)
    }
}

#[cfg(test)]
mod tests {
    use super::super::screens;
    use super::*;

    fn screen(step: usize) -> Screen {
        let mut all = screens::all().into_iter();
        all.find(|s| s.name == STEPS[step].screen).unwrap()
    }

    #[test]
    fn every_step_has_its_screen_and_few_sliders() {
        let names: Vec<_> = screens::all().into_iter().map(|s| s.name).collect();
        for s in &STEPS {
            // The photo comes with Windows 11, and is skipped where it is missing.
            assert!(names.iter().any(|n| n == s.screen) || s.title == "Photo");
            assert!((2..=5).contains(&s.knobs.len()));
        }
    }

    #[test]
    fn brightness_and_contrast_can_be_seen_where_they_are_offered() {
        for (n, s) in STEPS.iter().enumerate().filter(|(_, s)| s.title != "Photo") {
            let px = screen(n).sample().unwrap();
            for (knob, name, ..) in s.knobs {
                let Knob::Slider(i @ (engine::MIDTONES | engine::CONTRAST)) = *knob else {
                    continue;
                };
                for to in [80.0, 125.0] {
                    let set = engine::set_all(&[(i, to)]);
                    let change = |c: &engine::V3| {
                        let v = engine::encode(c[1].max(c[0]).max(c[2]));
                        (engine::curve(&set, 1, v) - v).abs()
                    };
                    let most = px.iter().map(change).fold(0.0, f64::max);
                    assert!(most > 0.02, "{name} at {to} does nothing on {}", s.title);
                }
            }
        }
        // White has only the monitor's own.
        let offered = |s: &&Step| s.knobs.contains(&BRIGHTNESS) && s.knobs.contains(&CONTRAST);
        assert_eq!(STEPS.iter().filter(offered).count(), STEPS.len() - 1);
    }

    #[test]
    fn sliders_that_were_all_set_once_stay_exactly_there() {
        let mut now = Settings::default();
        let mut g = Guide::new("a".into(), "b".into(), now, now);
        for step in 0..PURE_STEPS {
            if let Knob::Slider(i) = g.current().knobs[0].0 {
                now.set(i, engine::PARAMS[i].default + 7.0);
            }
            assert!(g.next(&screen(step), &now, Rating::Same));
        }
        assert_eq!(g.result(&now, &Eye::default()), now);
    }

    #[test]
    fn a_slider_set_on_several_pictures_is_balanced() {
        let mut now = Settings::default();
        let mut g = Guide::new("a".into(), "b".into(), now, now);
        g.step = PURE_STEPS;
        for (i, sat) in [90.0, 80.0].into_iter().enumerate() {
            now.set(engine::SATURATION, sat);
            g.next(&screen(PURE_STEPS + i), &now, Rating::Same);
        }
        let r = g.result(&now, &Eye::default())[engine::SATURATION];
        assert!(r > 80.0 && r < 90.0, "{r}");
    }

    #[test]
    fn going_back_forgets_what_came_after() {
        let start = Settings::default();
        let mut now = start;
        let mut g = Guide::new("a".into(), "b".into(), start, start);
        now.set(engine::WHITE_RGB, 90.0);
        g.next(&screen(0), &now, Rating::Same);
        now.set(engine::BLACKS, 20.0);
        g.next(&screen(1), &now, Rating::Same);
        g.back();
        assert_eq!((g.step, g.choices.len()), (1, 1));
        g.back();
        g.back();
        assert_eq!((g.step, g.choices.len()), (0, 0));
        assert_eq!(g.before, start);
    }

    #[test]
    fn the_ends_of_each_slider_do_what_they_say() {
        use super::super::engine::{curve, matrix, set_all};
        let hue_of = |band: usize, v: f64, pure: engine::V3| {
            let s = set_all(&[(BAND + band * 3, v)]);
            let c = engine::apply(&matrix(&s, None), pure);
            engine::to_hsv(c.map(|v| engine::encode(v)))[0]
        };
        // Red toward orange, green toward aqua, blue toward purple.
        assert!((1.0..60.0).contains(&hue_of(0, 60.0, [1.0, 0.0, 0.0])));
        assert!(hue_of(0, -60.0, [1.0, 0.0, 0.0]) > 300.0);
        assert!((121.0..180.0).contains(&hue_of(3, 60.0, [0.0, 1.0, 0.0])));
        assert!((60.0..119.0).contains(&hue_of(3, -60.0, [0.0, 1.0, 0.0])));
        assert!((241.0..300.0).contains(&hue_of(5, 60.0, [0.0, 0.0, 1.0])));
        assert!((180.0..239.0).contains(&hue_of(5, -60.0, [0.0, 0.0, 1.0])));
        let faint = |i, v| curve(&set_all(&[(i, v)]), 1, 12.0 / 255.0);
        assert!(faint(engine::BLACKS, 50.0) > faint(engine::BLACKS, -50.0));
        assert!(curve(&set_all(&[(engine::BLACK_POINT, 5.0)]), 1, 0.0) > 0.0);
        assert!(curve(&set_all(&[(engine::MIDTONES, 130.0)]), 1, 0.5) > 0.5);
    }
}

/// A made-up person matches a made-up monitor, whose real difference is known.
#[cfg(test)]
mod person {
    use super::super::panel::{first_guess, Kind, Source, Specs};
    use super::super::screens;
    use super::*;
    use engine::{M3, V3};

    /// What a monitor really shows: its own tone curve, colors and black.
    struct Panel {
        xyz: M3,
        gamma: f64,
        black: f64,
        white: V3,
    }

    fn lab(p: &Panel, white: &V3, s: Option<&Settings>, px: &[V3]) -> Vec<V3> {
        let m = s.map_or(engine::IDENTITY, |s| engine::matrix(s, None));
        px.iter()
            .map(|&c| {
                let c = engine::apply(&m, c);
                let v: V3 = std::array::from_fn(|i| {
                    let e = engine::encode(c[i]);
                    let e = s.map_or(e, |s| engine::curve(s, i, e));
                    p.black + (1.0 - p.black) * e.powf(p.gamma) * p.white[i]
                });
                let x = engine::apply(&p.xyz, v);
                let f = |t: f64| {
                    if t > 0.008856 {
                        t.cbrt()
                    } else {
                        7.787 * t + 16.0 / 116.0
                    }
                };
                let [x, y, z]: V3 = std::array::from_fn(|i| f(x[i] / white[i]));
                [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
            })
            .collect()
    }

    fn off(a: &[V3], b: &[V3]) -> f64 {
        let sum: f64 = a
            .iter()
            .zip(b)
            .map(|(a, b)| {
                let c = a[1].hypot(a[2]);
                let dc = b[1].hypot(b[2]) - c;
                let dl = b[0] - a[0];
                let dab = (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
                let dh2 = (dab - dc * dc).max(0.0);
                (dl * dl + (dc / (1.0 + 0.045 * c)).powi(2) + dh2 / (1.0 + 0.015 * c).powi(2))
                    .sqrt()
            })
            .sum();
        sum / a.len() as f64
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        fn normal(&mut self) -> f64 {
            (0..12).map(|_| self.next()).sum::<f64>() - 6.0
        }
    }

    fn put(s: &Settings, k: Knob, v: f64) -> Settings {
        let mut s = *s;
        match k {
            Knob::Slider(i) => s.set(i, v),
            Knob::Warmth(f) => {
                let g = s.tint(f).1;
                s.set_tint(f, v, g)
            }
            Knob::Green(f) => {
                let w = s.tint(f).0;
                s.set_tint(f, w, v)
            }
            Knob::Backlight => {}
        }
        s
    }
    fn get(s: &Settings, k: Knob) -> (f64, f64) {
        match k {
            Knob::Slider(i) => (s[i], (engine::PARAMS[i].max - engine::PARAMS[i].min)),
            Knob::Warmth(f) => (s.tint(f).0, 60.0),
            Knob::Green(f) => (s.tint(f).1, 60.0),
            Knob::Backlight => (0.0, 0.0),
        }
    }

    /// How far off the pictures are at the end, on average: with the last sliders, and
    /// with the balanced ones. `care` is how badly the person aims.
    fn runs(care: f64, seed: u64) -> (f64, f64) {
        let msi = [0.659, 0.333, 0.304, 0.625, 0.1436, 0.0645, 0.3127, 0.329];
        let benq = [0.672, 0.316, 0.278, 0.637, 0.1445, 0.067, 0.3127, 0.329];
        let specs = |g| Specs {
            own_bits: Some(8),
            sent_bits: Some(8),
            gamut: Some((g, Source::Monitor)),
        };
        let all = screens::all();
        let find = |n: &str| all.iter().find(|s| s.name == n);
        let judge = [
            "Skin tones",
            "Sunset",
            "Gray and its shades",
            "Strong colors",
        ];
        let judge: Vec<Vec<V3>> = judge
            .iter()
            .map(|n| find(n).unwrap().sample().unwrap())
            .collect();
        let mut rng = Rng(seed);
        let (mut last, mut balanced) = (0.0, 0.0);
        for _ in 0..4 {
            let gamma = 2.2 + 0.12 * rng.normal();
            let tint: V3 = std::array::from_fn(|_| 1.0 - 0.05 * rng.next());
            let r = Panel {
                xyz: engine::rgb_to_xyz(&benq),
                gamma: 2.2,
                black: 0.001,
                white: [1.0; 3],
            };
            let p = Panel {
                xyz: engine::rgb_to_xyz(&msi),
                gamma,
                black: 0.001,
                white: tint,
            };
            let white = engine::apply(&r.xyz, [1.0; 3]);
            let see = |s: &Settings, px: &[V3]| lab(&p, &white, Some(s), px);
            let start = Settings::default();
            let mut now = first_guess(&start, &specs(msi), &specs(benq));
            let mut g = Guide::new("r".into(), "t".into(), start, now);
            for step in &STEPS {
                let Some(screen) = find(step.screen) else {
                    continue;
                };
                let px = &screen.sample().unwrap();
                let goal = lab(&r, &white, None, px);
                let mut best = off(&goal, &see(&now, px));
                for round in 0..3 {
                    for &(k, ..) in step.knobs {
                        let (at, span) = get(&now, k);
                        if span == 0.0 {
                            continue;
                        }
                        let reach = span * [0.15, 0.06, 0.02][round];
                        let (mut top, mut to) = (best, None);
                        for i in -4..=4 {
                            let v = at + reach * i as f64 / 4.0;
                            let e = off(&goal, &see(&put(&now, k, v), px));
                            if e < top - 0.15 {
                                (top, to) = (e, Some(v));
                            }
                        }
                        if let Some(v) = to {
                            now = put(&now, k, v + span * 0.012 * care * rng.normal());
                            best = off(&goal, &see(&now, px));
                        }
                    }
                }
                // Nobody rates exactly.
                let felt = best * (0.25 * rng.normal()).exp();
                let rating = match felt {
                    f if f < 0.8 => Rating::Same,
                    f if f < 1.6 => Rating::VeryClose,
                    f if f < 3.0 => Rating::BitOff,
                    _ => Rating::FarOff,
                };
                g.next(screen, &now, rating);
            }
            let eye = Eye::new((&specs(msi), Kind::Ips), Kind::Ips, Some(msi));
            let score = |s: &Settings| {
                let one = |px: &Vec<V3>| off(&lab(&r, &white, None, px), &see(s, px));
                judge.iter().map(one).sum::<f64>() / judge.len() as f64 / 4.0
            };
            last += score(&now);
            balanced += score(&g.result(&now, &eye));
        }
        (last, balanced)
    }

    #[test]
    fn the_balance_beats_the_last_sliders() {
        std::thread::scope(|sc| {
            let all = [
                (1.0, 88172645463325252),
                (3.0, 88172645463333171),
                (3.0, 7046029254386353131),
            ];
            let all = all.map(|(care, seed)| sc.spawn(move || (care, runs(care, seed))));
            for h in all {
                let (care, (last, balanced)) = h.join().unwrap();
                println!("care {care}: last {last:.2}, balanced {balanced:.2}");
                assert!(
                    balanced < last * 0.95,
                    "care {care}: {last:.2} to {balanced:.2}"
                );
            }
        });
    }
}
