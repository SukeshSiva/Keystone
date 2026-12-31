//! The video downloads in the controls: paste a link, pick a format, and see what was
//! downloaded before. Nothing of it runs while it isn't shown, except a download.

use super::theme::{self, glyph};
use crate::config::unix_now;
use crate::core::video::{self, Choice, Entry, Info, State};
use crate::core::{launcher, video_tools};
use crate::ipc;
use eframe::egui::{self, Color32, CornerRadius, FontId, RichText, Sense, Vec2};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

pub struct Videos {
    link: String,
    looking: Option<Receiver<Result<Info, String>>>,
    found: Option<Info>,
    audio: bool,
    /// And whether the file is still where it was saved.
    history: Vec<(Entry, bool)>,
    ready: bool,
    setting_up: bool,
    status: video_tools::Status,
    read: Option<Instant>,
    /// The process of the setup takes a moment to show up.
    setup_started: Option<Instant>,
    error: Option<String>,
}

enum Act {
    Open,
    Show,
    CopyLink,
    Stop,
    Again,
    Forget,
}

impl Videos {
    /// Looks at the link right away, or offers the one that was copied.
    pub fn open(link: &str) -> Self {
        video_tools::keep_fresh();
        let copied = ipc::read_text().unwrap_or_default();
        let mut new = Self {
            link: video::link_in(&copied).unwrap_or_default(),
            looking: None,
            found: None,
            audio: false,
            history: Vec::new(),
            ready: false,
            setting_up: false,
            status: Default::default(),
            read: None,
            setup_started: None,
            error: None,
        };
        if !link.is_empty() {
            new.link = link.to_owned();
            if video_tools::ready() {
                new.look_up();
            }
        }
        new
    }

    fn refresh(&mut self) {
        let busy = self.setting_up || self.history.iter().any(|(e, _)| e.state.running());
        let every = Duration::from_millis(if busy { 400 } else { 2000 });
        if self.read.is_some_and(|at| at.elapsed() < every) {
            return;
        }
        self.read = Some(Instant::now());
        self.ready = video_tools::ready();
        let starting = self
            .setup_started
            .is_some_and(|at| at.elapsed() < Duration::from_secs(3));
        self.setting_up = !self.ready && (video_tools::working() || starting);
        if !self.ready {
            self.status = video_tools::Status::load();
        }
        let with_file = |e: Entry| {
            let there = e.there();
            (e, there)
        };
        self.history = video::history().into_iter().map(with_file).collect();
    }

    fn look_up(&mut self) {
        self.error = None;
        self.found = None;
        match video::link_in(&self.link) {
            Some(url) => {
                self.looking = Some(video::look_up(&url));
                self.link = url;
            }
            None => self.error = Some("Paste a link that starts with https://".into()),
        }
    }

    /// Goes one step back. Returns whether there was one, before leaving the downloads.
    pub fn back(&mut self) -> bool {
        self.looking.take().is_some() | self.found.take().is_some()
    }

    /// As a page of the full app, which has its own way to leave.
    pub fn page(&mut self, ui: &mut egui::Ui) {
        self.update();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                let about =
                    "From Instagram, YouTube, Facebook and more. Saved in your Downloads folder.";
                theme::page_title(ui, "Videos", about);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Open folder").clicked() {
                    open_downloads();
                }
                let further = self.looking.is_some() || self.found.is_some();
                if further && ui.button("Back to the history").clicked() {
                    self.back();
                }
            });
        });
        ui.add_space(12.0);
        self.body(ui);
        // For the progress of a download.
        ui.ctx().request_repaint_after(Duration::from_millis(400));
    }

    /// Returns whether to leave the downloads.
    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        self.update();
        let mut leave = false;
        ui.horizontal(|ui| {
            if theme::icon_button(ui, glyph::BACK, "Back").clicked() {
                leave = !self.back();
            }
            ui.label(theme::bold("Download video", 16.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let tip = "Open the Downloads folder";
                if theme::icon_button(ui, glyph::FOLDER, tip).clicked() {
                    open_downloads();
                }
            });
        });
        ui.add_space(4.0);
        self.body(ui);
        leave
    }

    fn update(&mut self) {
        self.refresh();
        if let Some(rx) = &self.looking {
            match rx.try_recv() {
                Ok(Ok(info)) => {
                    self.audio = info.video.is_empty();
                    (self.found, self.looking) = (Some(info), None);
                }
                Ok(Err(e)) => (self.error, self.looking) = (Some(e), None),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.looking = None,
            }
        }
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        if self.ready {
            self.link_row(ui);
        } else {
            self.setup(ui);
        }
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).size(12.0).color(theme::RED));
        }
        ui.add_space(6.0);
        match self.found.clone() {
            Some(info) => self.formats(ui, &info),
            None => self.past(ui),
        }
    }

    fn link_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let width = ui.available_width() - 66.0;
            let hint = "Paste an Instagram, YouTube, Facebook… link";
            let field = theme::text_field(ui, &mut self.link, hint, width - 20.0);
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let find = ui
                .add_enabled_ui(self.looking.is_none(), |ui| {
                    theme::primary_button(ui, "Find").clicked()
                })
                .inner;
            if (enter || find) && self.looking.is_none() {
                self.look_up();
            }
        });
        if self.looking.is_some() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(RichText::new("Looking at the link…").color(theme::TEXT_SECONDARY));
            });
        }
    }

    fn setup(&mut self, ui: &mut egui::Ui) {
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.setting_up {
                ui.label(theme::bold("Getting the tools", 14.0));
                let s = &self.status;
                let step = if s.step.is_empty() { "Starting" } else { &s.step };
                let text = match s.total {
                    0 => format!("{step}…"),
                    all => format!("{step} · {} of {}", size(s.done), size(all)),
                };
                ui.label(RichText::new(text).color(theme::TEXT_SECONDARY));
                bar(ui, part(s.done, s.total));
                ui.label(RichText::new("You can close this window meanwhile.").size(12.0));
                if ui.button("Stop").clicked() {
                    video::stop(video_tools::WORK);
                    self.setup_started = None;
                }
                return;
            }
            ui.label(theme::bold("Set up video downloads", 14.0));
            ui.label("Keystone needs two free tools for this. It gets them once and keeps them up to date.");
            ui.add_space(2.0);
            for (n, name, what) in [
                ("1", "yt-dlp", "finds the video behind a link (23 MB)"),
                ("2", "ffmpeg", "joins picture and sound, makes MP3s (200 MB)"),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.label(theme::bold(format!("{n}. {name}"), 13.0));
                    ui.label(RichText::new(what).size(12.0).color(theme::TEXT_SECONDARY));
                });
            }
            let from = "Straight from their pages on GitHub. They take 370 MB on your disk.";
            ui.label(RichText::new(from).size(12.0).color(theme::TEXT_MUTED));
            if !self.status.error.is_empty() {
                let e = RichText::new(&self.status.error).size(12.0);
                ui.label(e.color(theme::RED));
            }
            ui.add_space(4.0);
            if theme::primary_button(ui, "Download and set up").clicked() {
                self.error = video_tools::start_setup().err();
                self.setup_started = Some(Instant::now());
                (self.setting_up, self.status) = (true, Default::default());
            }
        });
    }

    fn formats(&mut self, ui: &mut egui::Ui, info: &Info) {
        ui.add(egui::Label::new(theme::bold(&info.title, 14.0)).truncate())
            .on_hover_text(&info.title);
        let mut about = info.site.clone();
        if info.seconds > 0 {
            let (m, s) = (info.seconds / 60, info.seconds % 60);
            about += &match m / 60 {
                0 => format!(" · {m}:{s:02}"),
                h => format!(" · {h}:{:02}:{s:02}", m % 60),
            };
        }
        if info.count > 1 {
            about += &format!(" · the first of {} videos", info.count);
        }
        ui.label(RichText::new(about).size(12.0).color(theme::TEXT_MUTED));
        if !info.video.is_empty() && !info.audio.is_empty() {
            ui.horizontal(|ui| {
                for (audio, label) in [(false, "Video"), (true, "Audio")] {
                    if theme::chip(ui, label, self.audio == audio).clicked() {
                        self.audio = audio;
                    }
                }
            });
        }
        let list = if self.audio { &info.audio } else { &info.video };
        let mut picked = None;
        egui::ScrollArea::vertical()
            .id_salt(("formats", self.audio))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for c in list {
                    if format_row(ui, c) {
                        picked = Some(c.clone());
                    }
                }
            });
        if let Some(c) = picked {
            match video::start(Entry::new(info, c)) {
                Ok(()) => {
                    self.found = None;
                    self.link.clear();
                }
                Err(e) => self.error = Some(e),
            }
            self.read = None;
        }
    }

    fn past(&mut self, ui: &mut egui::Ui) {
        if self.history.is_empty() {
            if self.ready && self.looking.is_none() {
                let text = "What you download shows up here, with its link and time.";
                ui.label(RichText::new(text).color(theme::TEXT_MUTED));
            }
            return;
        }
        ui.label(theme::bold("History", 13.5));
        let mut act = None;
        egui::ScrollArea::vertical()
            .id_salt("history")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, (e, there)) in self.history.iter().enumerate() {
                    let row = ui.push_id(&e.id, |ui| past_row(ui, e, *there)).inner;
                    act = row.map(|a| (i, a)).or(act.take());
                }
            });
        let Some((i, act)) = act else { return };
        let e = self.history[i].0.clone();
        match act {
            Act::Open => launcher::open_folder(e.file.as_ref()),
            Act::Show => show_in_folder(&e.file),
            Act::CopyLink => ui.ctx().copy_text(e.url),
            Act::Stop => video::stop(&e.id),
            Act::Again => self.error = video::start(e).err(),
            Act::Forget => video::forget(&e),
        }
        self.read = None;
    }
}

fn open_downloads() {
    if let Some(d) = video::downloads() {
        launcher::open_folder(&d);
    }
}

fn show_in_folder(file: &str) {
    use std::os::windows::process::CommandExt;
    // Explorer has its own idea of quotes. A file name can't contain any.
    let _ = std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{file}\""))
        .spawn();
}

fn format_row(ui: &mut egui::Ui, c: &Choice) -> bool {
    let size_of_row = Vec2::new(ui.available_width(), 38.0);
    let (rect, resp) = ui.allocate_exact_size(size_of_row, Sense::click());
    let on = resp.hovered() || resp.has_focus();
    let fill = if on {
        theme::CARD_HOVER
    } else {
        theme::CARD_BG
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(9), fill);
    use egui::Align2;
    let text = |x: f32, align, text: &str, font, color| {
        p.text(
            rect.left_center() + Vec2::new(x, 0.0),
            align,
            text,
            font,
            color,
        )
    };
    let label = FontId::new(13.5, theme::semibold());
    text(
        12.0,
        Align2::LEFT_CENTER,
        &c.label,
        label,
        theme::TEXT_PRIMARY,
    );
    let detail = match (c.audio, c.kind.as_str()) {
        (true, "mp3") => "plays everywhere",
        (true, "m4a") => "small, good for phones",
        (true, _) => "as the site has it",
        (_, "mp4") => "MP4",
        _ => "WebM",
    };
    let small = FontId::proportional(12.5);
    text(
        90.0,
        Align2::LEFT_CENTER,
        detail,
        small.clone(),
        theme::TEXT_SECONDARY,
    );
    let end = rect.width();
    if c.size > 0 {
        let about = size(c.size);
        text(
            end - 40.0,
            Align2::RIGHT_CENTER,
            &about,
            small,
            theme::TEXT_MUTED,
        );
    }
    let icon = FontId::new(14.0, theme::icons());
    text(
        end - 20.0,
        Align2::CENTER_CENTER,
        glyph::DOWNLOAD,
        icon,
        theme::TEXT_PRIMARY,
    );
    let name = format!("Download {} {detail}", c.label);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
    resp.clicked()
}

fn past_row(ui: &mut egui::Ui, e: &Entry, there: bool) -> Option<Act> {
    let mut act = None;
    let gone = e.state == State::Done && !there;
    let fade = |c: Color32| if gone { c.gamma_multiply(0.45) } else { c };
    let frame = theme::item_frame().fill(if gone {
        theme::CARD_BG.gamma_multiply(0.5)
    } else {
        theme::CARD_BG
    });
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        let title = theme::bold(&e.title, 13.0).color(fade(theme::TEXT_PRIMARY));
        let mut label = egui::Label::new(title).truncate();
        if there {
            label = label.sense(Sense::click());
        }
        let title = ui.add(label);
        if there {
            let title = title.on_hover_cursor(egui::CursorIcon::PointingHand);
            if title.on_hover_text("Play").clicked() {
                act = Some(Act::Open);
            }
        }
        let small = |text: String, color| RichText::new(text).size(12.0).color(color);
        let what = match e.choice.audio {
            true => e.choice.label.clone(),
            false => format!("{} {}", e.choice.label, e.choice.kind.to_uppercase()),
        };
        let mut about = format!("{} · {what}", e.site);
        if e.state == State::Done && e.total > 0 {
            about += &format!(" · {}", size(e.total));
        }
        about += &format!(" · {}", when(e.started));
        ui.add(egui::Label::new(small(about, fade(theme::TEXT_SECONDARY))).truncate());
        let link = small(e.url.clone(), fade(theme::TEXT_MUTED));
        ui.add(egui::Label::new(link).truncate())
            .on_hover_text(&e.url);
        if e.state.running() {
            bar(ui, part(e.done, e.total));
        }
        ui.horizontal(|ui| {
            let (text, color) = match e.state {
                State::Waiting => ("Starting…".into(), theme::TEXT_SECONDARY),
                State::Downloading if e.total > 0 => {
                    let text = format!("{} of {}", size(e.done), size(e.total));
                    (text, theme::TEXT_SECONDARY)
                }
                State::Downloading => (size(e.done), theme::TEXT_SECONDARY),
                State::Finishing => ("Finishing…".into(), theme::TEXT_SECONDARY),
                State::Done if gone => ("Moved or deleted".into(), theme::TEXT_MUTED),
                State::Done => ("In Downloads".into(), theme::GREEN),
                State::Failed => ("Failed".into(), theme::RED),
                State::Stopped => ("Stopped".into(), theme::TEXT_MUTED),
            };
            let state = ui.label(small(text, color));
            if !e.error.is_empty() {
                state.on_hover_text(&e.error);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut button = |ui: &mut egui::Ui, g: &str, tip: &str, a: Act| {
                    if theme::sized_icon_button(ui, g, tip, 26.0).clicked() {
                        act = Some(a);
                    }
                };
                if e.state.running() {
                    return button(ui, glyph::CLOSE, "Stop", Act::Stop);
                }
                let tip = "Remove from the history. The file stays.";
                button(ui, glyph::DELETE, tip, Act::Forget);
                button(ui, glyph::COPY, "Copy the link", Act::CopyLink);
                if there {
                    button(ui, glyph::FOLDER, "Show in folder", Act::Show);
                } else {
                    button(ui, glyph::DOWNLOAD, "Download again", Act::Again);
                }
            });
        });
        if e.state == State::Failed {
            let error = small(e.error.clone(), theme::TEXT_SECONDARY);
            ui.add(egui::Label::new(error).wrap());
        }
    });
    act
}

/// Unknown is drawn as an empty bar.
fn part(done: u64, total: u64) -> f32 {
    match total {
        0 => 0.0,
        t => (done as f32 / t as f32).clamp(0.0, 1.0),
    }
}

fn bar(ui: &mut egui::Ui, part: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
    let round = CornerRadius::same(3);
    ui.painter().rect_filled(rect, round, theme::BORDER_STRONG);
    let mut full = rect;
    full.set_width(rect.width() * part);
    ui.painter().rect_filled(full, round, theme::ACCENT);
}

fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    match mb {
        _ if mb >= 1000.0 => format!("{:.1} GB", mb / 1000.0),
        _ if mb >= 10.0 => format!("{mb:.0} MB"),
        _ => format!("{mb:.1} MB"),
    }
}

fn local(unix: u64) -> SYSTEMTIME {
    let ticks = (unix + 11_644_473_600) * 10_000_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut here: SYSTEMTIME = std::mem::zeroed();
        FileTimeToSystemTime(&ft, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut here);
        here
    }
}

fn when(unix: u64) -> String {
    say_when(&local(unix), &local(unix_now()))
}

fn say_when(t: &SYSTEMTIME, now: &SYSTEMTIME) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let time = format!("{:02}:{:02}", t.wHour, t.wMinute);
    if (t.wYear, t.wMonth, t.wDay) == (now.wYear, now.wMonth, now.wDay) {
        return format!("Today {time}");
    }
    let month = MONTHS[(t.wMonth.clamp(1, 12) - 1) as usize];
    match t.wYear == now.wYear {
        true => format!("{} {month} {time}", t.wDay),
        false => format!("{} {month} {}", t.wDay, t.wYear),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2};

    fn videos() -> Videos {
        Videos {
            link: String::new(),
            looking: None,
            found: None,
            audio: false,
            history: Vec::new(),
            ready: true,
            setting_up: false,
            status: Default::default(),
            // Far enough ahead that nothing is read from the disk.
            read: Some(Instant::now() + Duration::from_secs(1000)),
            setup_started: None,
            error: None,
        }
    }

    fn entry(title: &str, state: State) -> Entry {
        Entry {
            id: title.into(),
            title: title.into(),
            url: "https://youtu.be/abc".into(),
            site: "Youtube".into(),
            state,
            done: 5_000_000,
            total: 20_000_000,
            started: unix_now(),
            ..Default::default()
        }
    }

    struct Screen(egui::Context, f64);

    impl Screen {
        fn new() -> Self {
            let ctx = egui::Context::default();
            theme::apply_theme(&ctx);
            theme::compact(&ctx);
            Self(ctx, 0.0)
        }

        fn frame(&mut self, v: &mut Videos, events: Vec<Event>) -> Vec<(String, Pos2, Color32)> {
            self.1 += 0.05;
            let size = super::super::panel::SIZE;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size.into())),
                time: Some(self.1),
                events,
                ..Default::default()
            };
            let out = self.0.clone().run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| v.show(ui));
            });
            let texts = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => {
                    let color = t.galley.job.sections.first().map(|s| s.format.color);
                    let color = color.unwrap_or_default();
                    let at = t.visual_bounding_rect().center();
                    Some((t.galley.text().to_owned(), at, color))
                }
                _ => None,
            });
            texts.collect()
        }

        fn click(&mut self, v: &mut Videos, text: &str) {
            self.frame(v, vec![]);
            let all = self.frame(v, vec![]);
            let found = all.iter().find(|t| t.0 == text);
            let pos = found.unwrap_or_else(|| panic!("no {text} in {all:?}")).1;
            self.frame(v, vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                let button = Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                self.frame(v, vec![button]);
            }
        }
    }

    #[test]
    fn a_file_that_is_gone_is_gray() {
        let mut v = videos();
        let done = |title: &str| entry(title, State::Done);
        v.history = vec![(done("here"), true), (done("gone"), false)];
        let texts = Screen::new().frame(&mut v, vec![]);
        let color = |t: &str| texts.iter().find(|x| x.0 == t).unwrap().2;
        assert_eq!(color("here"), theme::TEXT_PRIMARY);
        assert_eq!(color("gone"), theme::TEXT_PRIMARY.gamma_multiply(0.45));
        assert!(texts.iter().any(|t| t.0 == "Moved or deleted"));
    }

    #[test]
    fn a_running_download_shows_how_far_it_is() {
        let mut v = videos();
        v.history = vec![(entry("a", State::Downloading), false)];
        let texts = Screen::new().frame(&mut v, vec![]);
        assert!(texts.iter().any(|t| t.0 == "5.0 MB of 20 MB"), "{texts:?}");
    }

    #[test]
    fn the_audio_tab_lists_the_audio() {
        let choice = |label: &str, audio| Choice {
            label: label.into(),
            audio,
            ..Default::default()
        };
        let mut v = videos();
        v.found = Some(Info {
            title: "Song".into(),
            video: vec![choice("1080p", false)],
            audio: vec![choice("MP3", true)],
            ..Default::default()
        });
        let mut s = Screen::new();
        s.click(&mut v, "Audio");
        let texts = s.frame(&mut v, vec![]);
        assert!(texts.iter().any(|t| t.0 == "MP3"));
        assert!(!texts.iter().any(|t| t.0 == "1080p"));
        assert!(v.back() && v.found.is_none() && !v.back());
    }

    #[test]
    fn a_link_that_is_none_says_so() {
        let mut v = videos();
        v.link = "cats".into();
        Screen::new().click(&mut v, "Find");
        assert!(v.looking.is_none() && v.error.is_some());
    }

    #[test]
    fn times_and_sizes_are_short() {
        let at = |y, m, d| SYSTEMTIME {
            wYear: y,
            wMonth: m,
            wDay: d,
            wHour: 9,
            wMinute: 5,
            ..unsafe { std::mem::zeroed() }
        };
        let now = at(2026, 12, 31);
        assert_eq!(say_when(&at(2026, 12, 31), &now), "Today 09:05");
        assert_eq!(say_when(&at(2026, 2, 3), &now), "3 Feb 09:05");
        assert_eq!(say_when(&at(2025, 2, 3), &now), "3 Feb 2025");
        assert_eq!(size(282_209_171), "282 MB");
        assert_eq!(size(2_500_000_000), "2.5 GB");
    }
}
