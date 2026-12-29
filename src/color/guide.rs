//! The guided match: one monitor is matched to another, one plain question at a time.

use super::engine::{self, Settings, BAND, COUNT};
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
    /// The target's sliders before the guide, and before the current step.
    pub start: Settings,
    before: Settings,
    choices: Vec<(usize, Choice)>,
}

impl Guide {
    pub fn new(reference: String, target: String, start: Settings) -> Self {
        Self {
            reference,
            target,
            step: 0,
            start,
            before: start,
            choices: Vec::new(),
        }
    }

    pub fn current(&self) -> &'static Step {
        &STEPS[self.step]
    }

    /// Notes what was chosen on this step and goes to the next. Returns whether there is one.
    pub fn next(&mut self, screen: &Screen, now: &Settings) -> bool {
        self.choices.retain(|(step, _)| *step < self.step);
        if let Some(picture) = screen.sample() {
            let moved = (0..COUNT)
                .filter(|&i| (now[i] - self.before[i]).abs() > 0.05)
                .collect();
            let choice = Choice {
                picture,
                settings: *now,
                moved,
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
        self.before = self.choices.last().map_or(self.start, |(_, c)| c.settings);
    }

    /// The settings that suit all steps best. Sliders that were set on only one step stay
    /// exactly where they were put.
    pub fn result(&self, now: &Settings, reported: Option<&[f64; 8]>) -> Settings {
        let choices: Vec<Choice> = self.choices.iter().map(|(_, c)| c.clone()).collect();
        let times = |i: usize| choices.iter().filter(|c| c.moved.contains(&i)).count();
        let shared: Vec<usize> = (0..COUNT).filter(|&i| times(i) > 1).collect();
        if shared.is_empty() {
            return *now;
        }
        let best = solve(&self.start, &choices, reported);
        let mut out = *now;
        shared.into_iter().for_each(|i| out.set(i, best[i]));
        out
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
    fn a_slider_set_once_stays_exactly_there() {
        let mut now = Settings::default();
        let mut g = Guide::new("a".into(), "b".into(), now);
        for step in 0..PURE_STEPS {
            if let Knob::Slider(i) = g.current().knobs[0].0 {
                now.set(i, engine::PARAMS[i].default + 7.0);
            }
            assert!(g.next(&screen(step), &now));
        }
        assert_eq!(g.result(&now, None), now);
    }

    #[test]
    fn a_slider_set_on_several_pictures_is_balanced() {
        let mut now = Settings::default();
        let mut g = Guide::new("a".into(), "b".into(), now);
        g.step = PURE_STEPS;
        for (i, sat) in [90.0, 80.0].into_iter().enumerate() {
            now.set(engine::SATURATION, sat);
            g.next(&screen(PURE_STEPS + i), &now);
        }
        let r = g.result(&now, None)[engine::SATURATION];
        assert!(r > 80.0 && r < 90.0, "{r}");
    }

    #[test]
    fn going_back_forgets_what_came_after() {
        let start = Settings::default();
        let mut now = start;
        let mut g = Guide::new("a".into(), "b".into(), start);
        now.set(engine::WHITE_RGB, 90.0);
        g.next(&screen(0), &now);
        now.set(engine::BLACKS, 20.0);
        g.next(&screen(1), &now);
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
