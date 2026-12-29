//! Puts the wanted look on the screens from its own thread, because Windows and the
//! monitors can take their time. Only the newest wish counts.

use super::engine::Settings;
use super::icc::Tuning;
use super::monitors::{self, Control, Monitor};
use super::store::{is_kept, is_ours, Store};
use super::{icc, monitors::PICTURE_MODE};
use crate::core::display;
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// As it was before Keystone.
    Previous(Option<String>),
    /// No correction at all.
    Plain,
    /// The sliders' curves, right now, without saving anything.
    Live(Settings),
    /// A saved profile file.
    Profile(String),
}

#[derive(Clone)]
pub struct Wish {
    pub monitor: Monitor,
    pub look: Look,
    /// Values for the monitor's own controls. The rest are left alone.
    pub controls: BTreeMap<u8, u32>,
}

#[derive(Debug)]
pub enum Event {
    Controls(String, Vec<(u8, Control)>),
    /// A control was set, and what the monitor says it is now.
    Set(String, u8, u32, Option<Control>),
    /// How much of the live curves Windows accepted.
    Strength(String, f64),
    /// A profile from elsewhere was in use here.
    Found(String, String),
    Failed(String),
    /// Monitors were plugged in, moved or turned off.
    MonitorsChanged,
}

#[derive(Default)]
struct Inbox {
    wishes: Option<Vec<Wish>>,
    stop: bool,
}

pub struct Worker {
    inbox: Arc<(Mutex<Inbox>, Condvar)>,
    pub events: Receiver<Event>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    /// `wake` is called after every event.
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        Self::start_from(HashMap::new(), wake)
    }

    /// `looks` is what is known to be on the screens already.
    pub fn start_from(looks: HashMap<String, Look>, wake: impl Fn() + Send + 'static) -> Self {
        let inbox = Arc::new((Mutex::new(Inbox::default()), Condvar::new()));
        let (tx, events) = std::sync::mpsc::channel();
        let theirs = inbox.clone();
        let thread = std::thread::spawn(move || {
            let send = move |e| {
                let _ = tx.send(e);
                wake();
            };
            run(&theirs, looks, &send);
        });
        Self {
            inbox,
            events,
            thread: Some(thread),
        }
    }

    pub fn wish(&self, wishes: Vec<Wish>) {
        self.inbox.0.lock().unwrap().wishes = Some(wishes);
        self.inbox.1.notify_one();
    }

    /// Carries out these last wishes and waits for it. Returns what went wrong.
    pub fn finish(mut self, wishes: Vec<Wish>) -> Option<String> {
        {
            let mut i = self.inbox.0.lock().unwrap();
            i.wishes = Some(wishes);
            i.stop = true;
        }
        self.inbox.1.notify_one();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.events.try_iter().find_map(|e| match e {
            Event::Failed(e) => Some(e),
            _ => None,
        })
    }
}

fn layout() -> Vec<(String, i32, i32)> {
    let key = |o: display::ActiveOutput| (o.gdi_name + &o.stable_id, o.origin.x, o.origin.y);
    let mut l: Vec<_> = display::active_outputs().into_iter().map(key).collect();
    l.sort();
    l
}

fn run(inbox: &(Mutex<Inbox>, Condvar), mut looks: HashMap<String, Look>, send: &dyn Fn(Event)) {
    let mut controls: HashMap<String, BTreeMap<u8, u32>> = HashMap::new();
    let mut wishes: Vec<Wish> = Vec::new();
    let mut seen = layout();
    let mut stop = false;
    let mut pause = Duration::from_secs(2);
    loop {
        let news = {
            let (lock, bell) = inbox;
            let mut i = lock.lock().unwrap();
            if i.wishes.is_none() && !i.stop {
                i = bell.wait_timeout(i, pause).unwrap().0;
            }
            stop |= i.stop;
            i.wishes.take()
        };
        let fresh = news.is_some();
        if let Some(n) = news {
            wishes = n;
        }
        for w in &wishes {
            let id = &w.monitor.id;
            if looks.get(id) != Some(&w.look) {
                show(&w.monitor, looks.get(id), &w.look, send);
                looks.insert(id.clone(), w.look.clone());
            } else if let (false, Look::Live(s)) = (fresh, &w.look) {
                // Sleep and mode changes reset the live curves.
                let device = &w.monitor.device;
                let neutral = monitors::ramp(&Settings::default(), 1.0);
                let lost = monitors::read_ramp(device).is_some_and(|r| r == neutral);
                if lost && !s.is_neutral() {
                    monitors::write_live(device, s);
                }
            }
        }
        // Monitors are slow to answer, so wait for the slider to rest first.
        let due = |known: &HashMap<String, BTreeMap<u8, u32>>| {
            wishes.iter().any(|w| {
                known
                    .get(&w.monitor.id)
                    .is_none_or(|k| w.controls.iter().any(|(c, v)| k.get(c) != Some(v)))
            })
        };
        if fresh && !stop && due(&controls) {
            pause = Duration::from_millis(120);
            continue;
        }
        pause = Duration::from_secs(2);
        for w in &wishes {
            // Something newer came in: the curves go first.
            if !stop && inbox.0.lock().unwrap().wishes.is_some() {
                break;
            }
            let id = &w.monitor.id;
            let known = controls.entry(id.clone()).or_insert_with(|| {
                let list = monitors::read_controls(&w.monitor);
                let known = list.iter().map(|(c, v)| (*c, v.now)).collect();
                send(Event::Controls(id.clone(), list));
                known
            });
            for (&code, &value) in &w.controls {
                if known.get(&code).is_some_and(|k| *k != value) {
                    known.insert(code, value);
                    let now = monitors::write_control(&w.monitor, code, value);
                    if code != PICTURE_MODE {
                        send(Event::Set(id.clone(), code, value, now));
                    }
                }
            }
        }
        if stop {
            return;
        }
        if !fresh {
            let now = layout();
            if now != seen {
                seen = now;
                looks.clear();
                controls.clear();
                send(Event::MonitorsChanged);
            }
        }
    }
}

fn show(m: &Monitor, from: Option<&Look>, to: &Look, send: &dyn Fn(Event)) {
    let neutral = || monitors::write_ramp(&m.device, &monitors::ramp(&Settings::default(), 1.0));
    match to {
        Look::Previous(before) => {
            stop_ours(m);
            let now = monitors::current_profile(m);
            match before {
                Some(before) if now.as_ref() != Some(before) => {
                    if let Err(e) = monitors::use_profile(m, before) {
                        send(Event::Failed(e));
                    }
                }
                Some(_) => {}
                // There is nothing else to use, so even the saved one has to go.
                None if from.is_some() => stop_all(m, is_kept),
                None => {}
            }
            // Curves loaded by something else are only touched if they were replaced.
            if from.is_some() {
                neutral();
            }
        }
        Look::Profile(file) => {
            // One correction at a time: the live curves go before the profile comes.
            neutral();
            let now = monitors::current_profile(m);
            if now.as_ref() == Some(file) {
                return;
            }
            note_found(m, now.as_ref(), send);
            match assign(m, file) {
                Err(e) => send(Event::Failed(e)),
                Ok(()) => {
                    if let Some(old) = now.filter(|n| is_ours(n)) {
                        monitors::stop_profile(m, &old);
                    }
                }
            }
        }
        Look::Plain | Look::Live(_) => {
            if !matches!(from, Some(Look::Plain | Look::Live(_))) {
                clear(m, send);
            }
            match to {
                Look::Live(s) => match monitors::write_live(&m.device, s) {
                    Some(k) => send(Event::Strength(m.id.clone(), k)),
                    None => send(Event::Failed(format!(
                        "Windows doesn't allow live changes on {}",
                        m.name
                    ))),
                },
                _ => {
                    neutral();
                }
            }
        }
    }
}

/// Uses one of our files, and gives it to Windows first if it isn't there. Windows also
/// says yes to a file it doesn't have, so what counts is what it uses afterwards.
fn assign(m: &Monitor, file: &str) -> Result<(), String> {
    let used = || monitors::current_profile(m).as_deref() == Some(file);
    if monitors::use_profile(m, file).is_ok() && used() {
        return Ok(());
    }
    monitors::install_profile(&Store::folder().join(file))?;
    monitors::use_profile(m, file)?;
    match used() {
        true => Ok(()),
        false => Err(format!("Windows didn't switch the profile on {}", m.name)),
    }
}

fn note_found(m: &Monitor, now: Option<&String>, send: &dyn Fn(Event)) {
    if let Some(name) = now.filter(|n| !is_ours(n) && !is_kept(n)) {
        send(Event::Found(m.id.clone(), name.clone()));
    }
}

fn stop_ours(m: &Monitor) {
    stop_all(m, is_ours);
}

fn stop_all(m: &Monitor, which: fn(&str) -> bool) {
    // More than one can be left behind after a crash.
    for _ in 0..8 {
        match monitors::current_profile(m).filter(|n| which(n)) {
            Some(name) if monitors::stop_profile(m, &name) => {}
            _ => return,
        }
    }
}

/// Leaves no correction by any profile. One from elsewhere stays assigned, under a
/// neutral one of ours.
fn clear(m: &Monitor, send: &dyn Fn(Event)) {
    stop_ours(m);
    let Some(other) = monitors::current_profile(m) else {
        return;
    };
    note_found(m, Some(&other), send);
    const NAME: &str = "Keystone neutral.icc";
    let path = Store::folder().join(NAME);
    if !path.is_file() {
        let tuning = Tuning {
            monitor: String::new(),
            model: String::new(),
            profile: "Neutral".into(),
            sliders: Settings::default(),
        };
        let icc = icc::build("Keystone neutral", &tuning, None);
        let made =
            std::fs::create_dir_all(Store::folder()).and_then(|_| std::fs::write(&path, icc));
        if made.is_err() {
            return;
        }
    }
    if let Err(e) = assign(m, NAME) {
        send(Event::Failed(e));
    }
}

#[cfg(test)]
mod tests {
    use super::super::engine;
    use super::super::store::{self, Part};
    use super::*;
    use std::time::Instant;

    fn wait(w: &Worker, what: &str, mut done: impl FnMut() -> bool) -> Vec<Event> {
        let began = Instant::now();
        while !done() {
            assert!(
                began.elapsed() < Duration::from_secs(8),
                "never happened: {what}"
            );
            std::thread::sleep(Duration::from_millis(30));
        }
        w.events.try_iter().collect()
    }

    /// Puts a monitor back, also when a check fails halfway.
    struct Restore(Monitor, Option<String>, monitors::Ramp, Vec<(u8, u32)>);

    impl Drop for Restore {
        fn drop(&mut self) {
            let Self(m, profile, ramp, controls) = self;
            stop_ours(m);
            stop_all(m, is_kept);
            if let Some(p) = profile {
                if monitors::current_profile(m).as_ref() != Some(p) {
                    let _ = monitors::use_profile(m, p);
                }
            }
            monitors::write_ramp(&m.device, ramp);
            for (code, now) in monitors::read_controls(m) {
                if let Some((_, v)) = controls.iter().find(|c| c.0 == code && c.1 != now.now) {
                    monitors::write_control(m, code, *v);
                }
            }
        }
    }

    /// Changes the colors of the connected monitors for a few seconds, then checks that
    /// everything is as it was. Point APPDATA somewhere else first.
    #[test]
    #[ignore = "changes the connected monitors"]
    fn real_monitors_follow_and_are_put_back() {
        let list = monitors::connected(|_, own| own.to_owned());
        assert!(!list.is_empty());
        for m in &list {
            let before = (monitors::current_profile(m), monitors::read_ramp(&m.device));
            let neutral = monitors::ramp(&Settings::default(), 1.0);
            let own = monitors::read_controls(m);
            let own = own.iter().map(|(c, v)| (*c, v.now)).collect();
            let _restore = Restore(m.clone(), before.0.clone(), before.1.unwrap(), own);
            println!("{} {} hdr={} {:?}", m.name, m.device, m.hdr, before.0);
            let w = Worker::start(|| {});
            let wish = |look, controls: &[(u8, u32)]| {
                w.wish(vec![Wish {
                    monitor: m.clone(),
                    look,
                    controls: controls.iter().copied().collect(),
                }])
            };

            // Just looking changes nothing.
            wish(Look::Previous(None), &[]);
            let mut controls = Vec::new();
            let mut seen = wait(&w, "reading the controls", || {
                for e in w.events.try_iter() {
                    if let Event::Controls(_, l) = e {
                        controls = l;
                        return true;
                    }
                }
                false
            });
            println!("  controls {controls:?}");
            let now = (monitors::current_profile(m), monitors::read_ramp(&m.device));
            assert_eq!(now, before);

            let s = engine::set_all(&[(engine::CONTRAST, 92.0), (engine::GRAY_RGB, 96.0)]);
            wish(Look::Live(s), &[]);
            let live = monitors::ramp(&s, 1.0);
            let ramp = || monitors::read_ramp(&m.device);
            seen.extend(wait(&w, "live curves", || ramp() == Some(live)));
            let during = monitors::current_profile(m);
            assert!(
                during.as_ref().is_none_or(|n| store::is_ours(n)),
                "{during:?}"
            );
            let found = seen.iter().find_map(|e| match e {
                Event::Found(_, name) => Some(name.clone()),
                _ => None,
            });
            assert_eq!(found, before.0, "the profile from before was not noted");

            let mut part = Part {
                monitor: m.name.clone(),
                sliders: s,
                ..Default::default()
            };
            let path = store::write_file("Self test", &mut part, m, false).unwrap();
            monitors::install_profile(&path).unwrap();
            wish(Look::Profile(part.file.clone()), &[]);
            let current = || monitors::current_profile(m);
            wait(&w, "the profile", || current().as_ref() == Some(&part.file));
            assert_eq!(ramp(), Some(neutral), "corrected twice");

            wish(Look::Plain, &[]);
            wait(&w, "no correction", || {
                current().as_ref() != Some(&part.file)
            });
            assert_eq!(ramp(), Some(neutral));

            // One that is kept in Windows stays there under others.
            let mut kept = part.clone();
            let path = store::write_file("Self test", &mut kept, m, true).unwrap();
            monitors::install_profile(&path).unwrap();
            wish(Look::Profile(kept.file.clone()), &[]);
            wait(&w, "the kept profile", || {
                current().as_ref() == Some(&kept.file)
            });
            wish(Look::Live(s), &[]);
            let noted = wait(&w, "live over the kept one", || ramp() == Some(live));
            assert!(!noted.iter().any(|e| matches!(e, Event::Found(..))));
            assert_ne!(current().as_ref(), Some(&kept.file));
            wish(Look::Profile(kept.file.clone()), &[]);
            wait(&w, "back to the kept one", || {
                current().as_ref() == Some(&kept.file)
            });
            wish(Look::Previous(found.clone()), &[]);
            wait(&w, "the one from before", || current() == before.0);
            wish(Look::Profile(kept.file.clone()), &[]);
            wait(&w, "the kept one once more", || {
                current().as_ref() == Some(&kept.file)
            });
            wish(Look::Previous(None), &[]);
            wait(&w, "nothing of ours", || {
                current().is_none_or(|n| !store::is_ours(&n) && !store::is_kept(&n))
            });

            let light = controls.iter().find(|c| c.0 == monitors::BACKLIGHT);
            let mut dimmed = true;
            if let Some((code, c)) = light.copied() {
                let other = if c.now > 0 { c.now - 1 } else { 1 };
                for v in [other, c.now] {
                    wish(Look::Plain, &[(code, v)]);
                    let (mut read, began) = (None, Instant::now());
                    while read.is_none() && began.elapsed() < Duration::from_secs(4) {
                        std::thread::sleep(Duration::from_millis(30));
                        for e in w.events.try_iter() {
                            if let Event::Set(_, _, asked, now) = e {
                                assert_eq!(asked, v);
                                read = now.map(|n| n.now);
                            }
                        }
                    }
                    println!("  brightness {v}: {read:?}");
                    dimmed &= read == Some(v);
                }
            }

            w.finish(vec![Wish {
                monitor: m.clone(),
                look: Look::Previous(found),
                controls: BTreeMap::new(),
            }]);
            store::delete_file(&part);
            store::delete_file(&kept);
            monitors::uninstall_profile("Keystone neutral.icc");
            assert_eq!(monitors::current_profile(m), before.0);
            assert_eq!(monitors::read_ramp(&m.device), Some(neutral));
            assert!(dimmed, "brightness didn't follow");
        }
    }
}
