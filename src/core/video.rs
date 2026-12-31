//! Downloads videos from links with yt-dlp. Reading a link happens in the window that asks.
//! A download has a process of its own, so that it goes on when the window closes, and that
//! ends with the download. Each one is a small file, which is the history too.

use super::video_tools;
use crate::config::{new_id, unix_now, AppConfig};
use crate::ipc::wide;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, CREATE_NO_WINDOW, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum State {
    #[default]
    Waiting,
    Downloading,
    /// Putting picture and sound together, or converting.
    Finishing,
    Done,
    Failed,
    Stopped,
}

impl State {
    pub fn running(self) -> bool {
        matches!(self, Self::Waiting | Self::Downloading | Self::Finishing)
    }
}

/// One of the formats a link offers.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    /// Which streams to take, in the words of yt-dlp.
    pub format: String,
    /// What it ends up as: mp4, webm, mp3...
    pub kind: String,
    pub audio: bool,
    /// About how many bytes, or 0.
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Info {
    pub url: String,
    pub title: String,
    pub site: String,
    pub seconds: u64,
    /// How many videos the link holds. Only the first is taken.
    pub count: u64,
    pub video: Vec<Choice>,
    pub audio: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub url: String,
    pub title: String,
    pub site: String,
    pub choice: Choice,
    pub started: u64,
    pub state: State,
    pub done: u64,
    pub total: u64,
    pub file: String,
    pub error: String,
}

impl Entry {
    pub fn new(info: &Info, choice: Choice) -> Self {
        Self {
            id: new_id(),
            url: info.url.clone(),
            title: info.title.clone(),
            site: info.site.clone(),
            total: choice.size,
            choice,
            started: unix_now(),
            ..Default::default()
        }
    }

    pub fn there(&self) -> bool {
        !self.file.is_empty() && Path::new(&self.file).is_file()
    }

    fn path(&self) -> PathBuf {
        folder().join(format!("{}.json", self.id))
    }

    fn save(&self) -> std::io::Result<()> {
        write_json(&self.path(), self)
    }
}

pub fn folder() -> PathBuf {
    AppConfig::config_dir().join("videos")
}

/// Whole or not at all, because another process may be reading it.
pub fn write_json(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string(value)?)?;
    let mut tries = 0;
    while let Err(e) = std::fs::rename(&tmp, path) {
        // Being read right now.
        tries += 1;
        if tries == 10 {
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Newest first.
pub fn history() -> Vec<Entry> {
    let Ok(files) = std::fs::read_dir(folder()) else {
        return Vec::new();
    };
    let mut all: Vec<Entry> = files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok())
        .collect();
    for e in &mut all {
        // The PC was turned off meanwhile, for example.
        if e.state.running() && unix_now() > e.started + 10 && !is_working(&e.id) {
            e.state = State::Stopped;
        }
    }
    all.sort_by(|a, b| (b.started, &b.id).cmp(&(a.started, &a.id)));
    all
}

/// Only takes it out of the history. The video stays.
pub fn forget(e: &Entry) {
    let _ = std::fs::remove_file(e.path());
}

pub fn start(mut e: Entry) -> Result<(), String> {
    e.state = State::Waiting;
    e.error.clear();
    e.done = 0;
    e.started = unix_now();
    let _ = std::fs::remove_file(stop_file(&e.id));
    e.save().map_err(|e| format!("Couldn't save: {e}"))?;
    start_worker(&["--video-job", &e.id]).inspect_err(|_| forget(&e))
}

pub fn start_worker(args: &[&str]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let started = Command::new(exe).args(args).spawn();
    started
        .map(|_| ())
        .map_err(|e| format!("Couldn't start: {e}"))
}

fn stop_file(id: &str) -> PathBuf {
    folder().join(format!("{id}.stop"))
}

pub fn stop(id: &str) {
    let _ = std::fs::create_dir_all(folder());
    let _ = std::fs::write(stop_file(id), "");
}

pub fn told_to_stop(id: &str) -> bool {
    stop_file(id).exists()
}

pub fn clear_stop(id: &str) {
    let _ = std::fs::remove_file(stop_file(id));
}

fn worker_name(id: &str) -> Vec<u16> {
    wide(&format!("Local\\KeystoneRs_Video_{id}"))
}

/// Shows that a process is at work on this, for as long as it runs. `None` if one is already.
pub fn begin_work(id: &str) -> Option<HANDLE> {
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 1, worker_name(id).as_ptr());
        (!h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS).then_some(h)
    }
}

pub fn is_working(id: &str) -> bool {
    unsafe {
        let h = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, worker_name(id).as_ptr());
        if !h.is_null() {
            CloseHandle(h);
        }
        !h.is_null()
    }
}

/// A program without a window. It and what it started end when this is dropped, or when
/// this process ends in any way.
pub struct Leashed {
    pub child: Child,
    job: HANDLE,
}

// The handle works from any thread.
unsafe impl Send for Leashed {}

impl Drop for Leashed {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.job) };
    }
}

pub fn run_leashed(command: &mut Command) -> std::io::Result<Leashed> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as _,
            std::mem::size_of_val(&info) as u32,
        );
        AssignProcessToJobObject(job, child.as_raw_handle());
        Ok(Leashed { child, job })
    }
}

fn yt_dlp() -> Command {
    let mut c = Command::new(video_tools::yt_dlp());
    c.args(["--ignore-config", "--encoding", "utf-8", "--no-playlist"])
        .args(["--playlist-items", "1", "--socket-timeout", "20"])
        // YouTube only shows all its formats to something that runs JavaScript.
        .args(["--js-runtimes", "deno", "--js-runtimes", "node"])
        .arg("--ffmpeg-location")
        .arg(video_tools::folder());
    c
}

/// The web address in what was pasted, if there is one.
pub fn link_in(text: &str) -> Option<String> {
    let word = text
        .split_whitespace()
        .find(|w| w.starts_with("https://") || w.starts_with("http://"))?;
    let host = word.split('/').nth(2)?;
    (host.contains('.') && word.len() < 2000).then(|| word.to_owned())
}

/// Asks what a link offers. The answer arrives later. Dropping the receiver doesn't stop it,
/// but it ends with this process.
pub fn look_up(url: &str) -> Receiver<Result<Info, String>> {
    let (tx, rx) = channel();
    let url = url.to_owned();
    std::thread::spawn(move || {
        let mut found = read_link(&url);
        // Sites change all the time, and a newer yt-dlp usually knows about it.
        if found.is_err() && video_tools::update_after_trouble() {
            found = read_link(&url);
        }
        let _ = tx.send(found);
    });
    rx
}

fn read_link(url: &str) -> Result<Info, String> {
    let mut command = yt_dlp();
    command.args(["-J", "--no-warnings", "--"]).arg(url);
    let mut run = run_leashed(&mut command)
        .or_else(|_| {
            // Being replaced by a newer one.
            std::thread::sleep(Duration::from_secs(1));
            run_leashed(&mut command)
        })
        .map_err(|e| format!("Couldn't start yt-dlp: {e}"))?;
    let errors = run.child.stderr.take().map(lines);
    let mut out = Vec::new();
    if let Some(mut s) = run.child.stdout.take() {
        let _ = s.read_to_end(&mut out);
    }
    let _ = run.child.wait();
    let errors: Vec<String> = errors.map(|e| e.iter().collect()).unwrap_or_default();
    match serde_json::from_slice::<Value>(&out) {
        Ok(v) if v.is_object() => read_info(url, &v),
        _ => Err(plain_error(&errors)),
    }
}

/// Each line as soon as it is there.
fn lines(from: impl Read + Send + 'static) -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        while from.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let text = String::from_utf8_lossy(&line).trim_end().to_owned();
            line.clear();
            if tx.send(text).is_err() {
                break;
            }
        }
    });
    rx
}

/// What went wrong, for someone who doesn't know yt-dlp.
fn plain_error(errors: &[String]) -> String {
    let Some(error) = errors.iter().rev().find(|l| l.starts_with("ERROR:")) else {
        return "That didn't work. Try again in a moment.".into();
    };
    let lower = error.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if has(&["unsupported url", "no video", "there is no video"]) {
        return "There is no video to download at this link.".into();
    }
    if has(&["log in", "login", "sign in", "cookies", "registered users"]) {
        return "This site only shows it to people who are signed in, so it can't be downloaded."
            .into();
    }
    if has(&["private", "unavailable", "removed", "not available"]) {
        return "This video is private, removed or not available here.".into();
    }
    if has(&["getaddrinfo", "timed out", "connection", "resolve"]) {
        return "Couldn't reach the site. Check your internet connection.".into();
    }
    let text = error.trim_start_matches("ERROR:").trim();
    let text = text.split("; please report").next().unwrap_or(text);
    text.chars().take(160).collect()
}

fn read_info(url: &str, v: &Value) -> Result<Info, String> {
    let nothing = || "There is no video to download at this link.".to_owned();
    // Several videos in one post.
    let first = match v["entries"].as_array() {
        Some(all) => all.iter().find(|e| e.is_object()).ok_or_else(nothing)?,
        None => v,
    };
    let text = |v: &Value, key: &str| v[key].as_str().unwrap_or("").trim().to_owned();
    let mut info = Info {
        url: url.to_owned(),
        title: text(first, "title"),
        site: text(first, "extractor_key"),
        seconds: first["duration"].as_f64().unwrap_or(0.0) as u64,
        count: v["playlist_count"].as_u64().unwrap_or(1).max(1),
        ..Default::default()
    };
    if info.site == "Youtube" {
        info.site = "YouTube".into();
    }
    if info.title.is_empty() {
        info.title = "Video".into();
    }
    if info.site.is_empty() || info.site == "Generic" {
        let host = url.split('/').nth(2).unwrap_or("");
        info.site = host.trim_start_matches("www.").to_owned();
    }
    let empty = Vec::new();
    let formats = first["formats"].as_array().unwrap_or(&empty);
    (info.video, info.audio) = choices(formats);
    if info.video.is_empty() && info.audio.is_empty() {
        return Err(nothing());
    }
    Ok(info)
}

const STEREO: &str = "[audio_channels<=?2]";

/// The best stream of each quality and kind of file, best first.
fn choices(formats: &[Value]) -> (Vec<Choice>, Vec<Choice>) {
    let codec = |f: &Value, key: &str| f[key].as_str().unwrap_or("").to_owned();
    let size = |f: &Value| {
        let known = f["filesize"].as_f64().or(f["filesize_approx"].as_f64());
        known.unwrap_or(0.0) as u64
    };
    let ext = |f: &Value| f["ext"].as_str().unwrap_or("").to_owned();
    let sound_only = |f: &Value| {
        let sound_file = ["m4a", "mp3", "opus", "ogg", "aac", "wav", "flac"];
        codec(f, "vcodec") == "none" || sound_file.contains(&ext(f).as_str())
    };
    let sound: Vec<&Value> = formats
        .iter()
        .filter(|f| sound_only(f) && codec(f, "acodec") != "none")
        .filter(|f| ext(f) != "mhtml")
        .collect();
    let sound_size = |kinds: &[&str]| {
        let of = |f: &&&Value| {
            let id = f["format_id"].as_str().unwrap_or("");
            kinds.contains(&ext(f).as_str())
                && !id.ends_with("-drc")
                && f["audio_channels"].as_u64().unwrap_or(2) <= 2
        };
        sound.iter().filter(of).map(|f| size(f)).max().unwrap_or(0)
    };

    // Quality, frames per second above the usual, what the site calls it if it doesn't say how
    // large it is, and the kind of file.
    type Key = (u64, bool, String, String);
    type Rank = (bool, bool, bool, u64);
    let mut best: Vec<(Key, Rank, &Value)> = Vec::new();
    let mut has_sound = !sound.is_empty();
    for f in formats {
        if sound_only(f) || ext(f) == "mhtml" || f["format_id"].as_str().is_none() {
            continue;
        }
        has_sound |= codec(f, "acodec") != "none";
        let side = |key: &str| f[key].as_u64().unwrap_or(0);
        // Upright videos are named after their width, like everywhere else.
        let lines = match (side("width"), side("height")) {
            (0, h) => h,
            (w, h) => w.min(h),
        };
        let fast = f["fps"].as_f64().unwrap_or(0.0) >= 49.0;
        let kind = if ext(f) == "webm" { "webm" } else { "mp4" };
        let plays_anywhere = codec(f, "vcodec").starts_with("avc");
        let direct = !codec(f, "protocol").contains("m3u8");
        let rate = f["tbr"].as_f64().unwrap_or(0.0) as u64;
        let rank = (plays_anywhere, direct, size(f) > 0, rate);
        let id = f["format_id"].as_str().unwrap_or("");
        let name = match lines {
            0 if id.chars().all(|c| c.is_ascii_alphabetic()) => id.to_uppercase(),
            0 => "Standard".into(),
            _ => String::new(),
        };
        let key = (lines, fast, name, kind.to_owned());
        match best.iter_mut().find(|b| b.0 == key) {
            Some(b) if b.1 >= rank => {}
            Some(b) => (b.1, b.2) = (rank, f),
            None => best.push((key, rank, f)),
        }
    }
    if best.iter().any(|b| (b.0).0 > 0) {
        best.retain(|b| (b.0).0 > 0);
    }
    best.sort_by_key(|((lines, fast, name, kind), ..)| {
        std::cmp::Reverse((*lines, *fast, name == "HD", kind == "mp4"))
    });
    let video = best.into_iter().map(|((lines, fast, name, kind), _, f)| {
        let id = f["format_id"].as_str().unwrap_or("");
        let silent = codec(f, "acodec") == "none" && !sound.is_empty();
        let mp4 = kind == "mp4";
        let format = match (silent, mp4) {
            (false, _) => id.to_owned(),
            (true, true) => {
                format!("{id}+ba[ext=m4a][acodec^=mp4a]{STEREO}/{id}+ba[ext=m4a]/{id}+ba/{id}")
            }
            (true, false) => format!("{id}+ba[ext=webm]{STEREO}/{id}+ba[ext=webm]/{id}+ba/{id}"),
        };
        let extra = match (silent, mp4) {
            (false, _) => 0,
            (true, true) => sound_size(&["m4a"]),
            (true, false) => sound_size(&["webm"]),
        };
        let label = match lines {
            0 => name,
            n => format!("{n}p{}", if fast { "60" } else { "" }),
        };
        let size = match size(f) {
            0 => 0,
            s => s + extra,
        };
        Choice {
            label,
            format,
            kind,
            audio: false,
            size,
        }
    });
    let video = video.collect();

    let mut audio = Vec::new();
    if has_sound {
        let mut add = |label: &str, kind: &str, first: &str, size: u64| {
            audio.push(Choice {
                label: label.into(),
                format: format!("{first}ba{STEREO}/ba/b"),
                kind: kind.into(),
                audio: true,
                size,
            })
        };
        add("MP3", "mp3", "", 0);
        let aac = format!("ba[ext=m4a][acodec^=mp4a]{STEREO}/");
        add("M4A", "m4a", &aac, sound_size(&["m4a"]));
        if sound.iter().any(|f| codec(f, "acodec") == "opus") {
            let opus = format!("ba[acodec=opus]{STEREO}/");
            add("Opus", "opus", &opus, sound_size(&["webm", "opus"]));
        }
    }
    (video, audio)
}

pub fn downloads() -> Option<PathBuf> {
    unsafe {
        let mut p = std::ptr::null_mut();
        let ok = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut p) == 0;
        let path = ok.then(|| {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)))
        });
        windows_sys::Win32::System::Com::CoTaskMemFree(p as _);
        path
    }
}

/// The process of one download.
pub fn run_job(id: &str) -> i32 {
    // It becomes part of file names.
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return 1;
    }
    let Some(_working) = begin_work(id) else {
        return 1;
    };
    let path = folder().join(format!("{id}.json"));
    let read = || serde_json::from_str::<Entry>(&std::fs::read_to_string(path).ok()?).ok();
    let Some(mut e) = read() else {
        return 1;
    };
    let tmp = folder().join(format!("{id}-parts"));
    let done = download(&mut e, &tmp);
    // What was stopped lets go of its files a moment later.
    for _ in 0..20 {
        if !tmp.exists() || std::fs::remove_dir_all(&tmp).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    clear_stop(id);
    match done {
        Ok(state) => e.state = state,
        Err(why) => {
            e.state = State::Failed;
            e.error = why;
        }
    }
    let _ = e.save();
    (e.state != State::Done) as i32
}

const PROGRESS: &str = "download:KS|%(progress.status)s|%(progress.downloaded_bytes)s|\
                        %(progress.total_bytes)s|%(progress.total_bytes_estimate)s";

fn download(e: &mut Entry, tmp: &Path) -> Result<State, String> {
    let to = downloads().ok_or("Couldn't find your Downloads folder.")?;
    let mut c = yt_dlp();
    c.args(["-f", &e.choice.format, "--newline", "--progress"])
        .args(["--progress-template", PROGRESS])
        .args(["--progress-template", "postprocess:KSJOIN"])
        .args(["--print", "after_move:KSFILE|%(filepath)s"])
        .args(["--windows-filenames", "--no-mtime", "--no-warnings"]);
    if e.choice.audio {
        c.args(["-x", "--audio-quality", "0", "--audio-format"])
            .arg(&e.choice.kind);
    } else if e.choice.kind == "webm" {
        c.args(["--merge-output-format", "webm/mkv"]);
    } else {
        c.args(["--merge-output-format", "mp4"]);
    }
    let label = if e.choice.audio { "" } else { &e.choice.label };
    let label: String = label.chars().filter(|c| c.is_alphanumeric()).collect();
    let label = format!("{label} ").trim_start().to_owned();
    c.args(["-o", &format!("%(title).120B {label}[%(id).40B].%(ext)s")])
        .arg("-P")
        .arg(format!("home:{}", to.display()))
        .arg("-P")
        .arg(format!("temp:{}", tmp.display()))
        .arg("--")
        .arg(&e.url);

    let mut run = run_leashed(&mut c).map_err(|e| format!("Couldn't start yt-dlp: {e}"))?;
    let errors = run.child.stderr.take().map(lines);
    let out = lines(
        run.child
            .stdout
            .take()
            .ok_or("Couldn't read from yt-dlp.")?,
    );
    let mut progress = Progress::new(e.choice.size);
    let mut saved = Instant::now();
    loop {
        match out.recv_timeout(Duration::from_millis(250)) {
            Ok(line) => {
                if let Some(file) = line.strip_prefix("KSFILE|") {
                    e.file = file.to_owned();
                } else if line.starts_with("KSJOIN") {
                    e.state = State::Finishing;
                } else if progress.read(&line) {
                    e.state = State::Downloading;
                    (e.done, e.total) = (progress.done(), progress.total());
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if saved.elapsed() > Duration::from_millis(400) {
            if told_to_stop(&e.id) {
                return Ok(State::Stopped);
            }
            let _ = e.save();
            saved = Instant::now();
        }
    }
    let ok = run.child.wait().is_ok_and(|s| s.success());
    if ok && e.there() {
        let size = std::fs::metadata(&e.file).map_or(0, |m| m.len());
        (e.done, e.total) = (size, size);
        return Ok(State::Done);
    }
    let errors: Vec<String> = errors.map(|e| e.iter().collect()).unwrap_or_default();
    AppConfig::log(&format!("Video download failed: {}", errors.join(" / ")));
    Err(plain_error(&errors))
}

/// Picture and sound are often two downloads, shown as one.
struct Progress {
    expected: u64,
    before: u64,
    now: u64,
    of: u64,
}

impl Progress {
    fn new(expected: u64) -> Self {
        Self {
            expected,
            before: 0,
            now: 0,
            of: 0,
        }
    }

    fn read(&mut self, line: &str) -> bool {
        let Some(rest) = line.strip_prefix("KS|") else {
            return false;
        };
        let mut parts = rest.split('|');
        let status = parts.next().unwrap_or("");
        let mut number = || {
            let n = parts.next().and_then(|p| p.parse::<f64>().ok());
            n.unwrap_or(0.0) as u64
        };
        let (now, total, estimate) = (number(), number(), number());
        self.now = now;
        self.of = total.max(estimate).max(now);
        if status == "finished" {
            self.before += self.of;
            (self.now, self.of) = (0, 0);
        }
        true
    }

    fn done(&self) -> u64 {
        self.before + self.now
    }

    fn total(&self) -> u64 {
        self.expected.max(self.before + self.of)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_the_link_in_what_was_pasted() {
        let found = link_in("look: https://youtu.be/abc?si=1 lol");
        assert_eq!(found.as_deref(), Some("https://youtu.be/abc?si=1"));
        for no in ["", "youtube", "https://", "--exec calc", "file:///c:/a.b"] {
            assert_eq!(link_in(no), None, "{no}");
        }
    }

    #[test]
    fn offers_each_quality_once_with_the_best_first() {
        let video = |id: &str, ext: &str, h: u64, fps: u64, codec: &str, size: u64| {
            json!({"format_id": id, "ext": ext, "width": h * 16 / 9, "height": h, "fps": fps,
                "vcodec": codec, "acodec": "none", "filesize": size, "protocol": "https"})
        };
        let formats = [
            json!({"format_id": "sb0", "ext": "mhtml", "vcodec": "none", "acodec": "none"}),
            json!({"format_id": "140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2",
                "filesize": 10}),
            json!({"format_id": "251", "ext": "webm", "vcodec": "none", "acodec": "opus",
                "filesize": 20}),
            video("398", "mp4", 720, 60, "av01.0", 70),
            video("298", "mp4", 720, 60, "avc1.4d", 160),
            video("302", "webm", 720, 60, "vp9", 130),
            video("315", "webm", 2160, 60, "vp9", 900),
            video("136", "mp4", 720, 30, "avc1.4d", 90),
        ];
        let (v, a) = choices(&formats);
        let shown: Vec<_> = v
            .iter()
            .map(|c| (c.label.as_str(), c.kind.as_str(), c.size))
            .collect();
        let expected = [
            ("2160p60", "webm", 920),
            ("720p60", "mp4", 170),
            ("720p60", "webm", 150),
            ("720p", "mp4", 100),
        ];
        assert_eq!(shown, expected);
        assert!(v[1].format.starts_with("298+ba[ext=m4a]"));
        let kinds: Vec<_> = a.iter().map(|c| (c.kind.as_str(), c.size)).collect();
        assert_eq!(kinds, [("mp3", 0), ("m4a", 10), ("opus", 20)]);
    }

    #[test]
    fn reads_posts_with_upright_and_unnamed_videos() {
        let post = json!({"playlist_count": 3, "entries": [null, {"title": "Reel",
            "extractor_key": "Instagram", "duration": 12.6, "formats": [
            {"format_id": "0", "ext": "mp4"},
            {"format_id": "v", "ext": "mp4", "width": 720, "height": 1280}]}]});
        let info = read_info("https://www.instagram.com/reel/x", &post).unwrap();
        assert_eq!(
            (info.title.as_str(), info.count, info.seconds),
            ("Reel", 3, 12)
        );
        let shown: Vec<_> = info
            .video
            .iter()
            .map(|c| (c.label.as_str(), c.format.as_str()))
            .collect();
        assert_eq!(shown, [("720p", "v")]);
        assert_eq!(info.audio.len(), 2);
        assert!(read_info("https://a.b/c", &json!({"entries": []})).is_err());

        let unnamed = ["7", "8", "sd", "hd"].map(|id| json!({"format_id": id, "ext": "mp4"}));
        let shown: Vec<_> = choices(&unnamed).0.into_iter().map(|c| c.label).collect();
        assert_eq!(shown, ["HD", "Standard", "SD"]);
    }

    #[test]
    fn picture_and_sound_are_one_progress() {
        let mut p = Progress::new(110);
        assert!(!p.read("[info] something"));
        assert!(p.read("KS|downloading|50|100|NA"));
        assert_eq!((p.done(), p.total()), (50, 110));
        p.read("KS|finished|100|100|NA");
        p.read("KS|downloading|5|NA|12.7");
        assert_eq!((p.done(), p.total()), (105, 112));
    }

    #[test]
    fn errors_are_in_plain_words() {
        let say = |e: &str| plain_error(&["WARNING: x".into(), e.into()]);
        assert!(say("ERROR: Unsupported URL: https://a.b").contains("no video"));
        assert!(say("ERROR: [Instagram] a: login required").contains("signed in"));
        assert!(say("ERROR: [x] odd; please report this issue on").ends_with("odd"));
    }

    /// Downloads for real, into the Downloads folder. Needs the tools in the APPDATA it gets.
    /// KEYSTONE_LINK is the link, KEYSTONE_FORMAT a format to look for.
    #[test]
    #[ignore]
    fn zz_downloads_a_real_link() {
        let url = std::env::var("KEYSTONE_LINK").unwrap();
        let wanted = std::env::var("KEYSTONE_FORMAT").unwrap_or_default();
        let info = read_link(&url).unwrap();
        println!("{} | {} | {} s", info.title, info.site, info.seconds);
        let mut all = info.video.iter().chain(&info.audio);
        for c in all.clone() {
            println!("  {} {} {}", c.label, c.kind, c.size);
        }
        let fits = |c: &&Choice| wanted.is_empty() || format!("{} {}", c.label, c.kind) == wanted;
        let e = Entry::new(&info, all.find(fits).unwrap().clone());
        e.save().unwrap();
        assert_eq!(run_job(&e.id), 0);
        let e = history().into_iter().find(|x| x.id == e.id).unwrap();
        println!("{} ({} bytes)", e.file, e.total);
        assert!(e.there() && e.state == State::Done && e.total > 0);
    }
}
