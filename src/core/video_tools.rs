//! The two free programs that the video downloads need: yt-dlp, which knows the sites, and
//! ffmpeg, which joins picture and sound. They come from their own pages on GitHub, on
//! request, and are kept up to date from then on, but only while downloads are used.

use super::leash::run_leashed;
use super::video::{self, begin_work, told_to_stop, write_json};
use crate::config::{unix_now, AppConfig};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const YT_DLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const FFMPEG: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest";
const FFMPEG_ZIP: &str = "ffmpeg-master-latest-win64-gpl.zip";

const DAY: u64 = 24 * 60 * 60;
/// It hardly changes for what is done here, and is large.
const FFMPEG_DAYS: u64 = 90;

/// The name of the process that gets them, next to the downloads.
pub const WORK: &str = "setup";

/// How far it is, for the window to show.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub step: String,
    pub done: u64,
    pub total: u64,
    pub error: String,
    /// When a newer yt-dlp was last looked for, and when ffmpeg was last downloaded.
    pub checked: u64,
    pub ffmpeg: u64,
}

impl Status {
    fn path() -> PathBuf {
        folder().join("status.json")
    }

    pub fn load() -> Self {
        let text = std::fs::read_to_string(Self::path()).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn save(&self) {
        let _ = write_json(&Self::path(), self);
    }
}

pub fn folder() -> PathBuf {
    AppConfig::config_dir().join("tools")
}

pub fn yt_dlp() -> PathBuf {
    folder().join("yt-dlp.exe")
}

pub fn ready() -> bool {
    let there = |f: &str| folder().join(f).is_file();
    there("yt-dlp.exe") && there("ffmpeg.exe") && there("ffprobe.exe")
}

pub fn working() -> bool {
    video::is_working(WORK)
}

/// Gets what is missing, in a process of its own.
pub fn start_setup() -> Result<(), String> {
    video::clear_stop(WORK);
    video::start_worker(&["--video-setup"])
}

/// Looks for newer versions once a day, in the background.
pub fn keep_fresh() {
    if ready() && unix_now() > Status::load().checked + DAY && !working() {
        let _ = start_setup();
    }
}

/// Whether there is a newer yt-dlp now, after a link that didn't work.
pub fn update_after_trouble() -> bool {
    let mut status = Status::load();
    if unix_now() < status.checked + 60 * 60 {
        return false;
    }
    let Some(work) = begin_work(WORK) else {
        return false;
    };
    let newer = update_yt_dlp();
    status.checked = unix_now();
    status.save();
    unsafe { windows_sys::Win32::Foundation::CloseHandle(work) };
    newer
}

/// The process of the setup and of the daily check.
pub fn run_setup() -> i32 {
    let Some(_working) = begin_work(WORK) else {
        return 1;
    };
    let mut status = Status::load();
    status.error.clear();
    let done = set_up(&mut status);
    let _ = std::fs::remove_dir_all(parts());
    video::clear_stop(WORK);
    (status.step, status.done, status.total) = Default::default();
    if let Err(e) = &done {
        AppConfig::log(&format!("Video tools: {e}"));
        // What is there still works, so a failed check is no news.
        if !ready() {
            status.error = e.clone();
        }
    }
    status.save();
    done.is_err() as i32
}

fn parts() -> PathBuf {
    folder().join("parts")
}

fn set_up(status: &mut Status) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(parts());
    std::fs::create_dir_all(parts()).map_err(|e| format!("Couldn't make a folder: {e}"))?;
    if yt_dlp().is_file() {
        if unix_now() > status.checked + DAY {
            update_yt_dlp();
            status.checked = unix_now();
        }
    } else {
        let new = fetch(
            status,
            YT_DLP,
            "yt-dlp.exe",
            "SHA2-256SUMS",
            "1 of 2: yt-dlp",
        )?;
        put_in_place(&new, &yt_dlp())?;
        status.checked = unix_now();
    }
    let missing = !ready();
    if missing || unix_now() > status.ffmpeg + FFMPEG_DAYS * DAY {
        let zip = fetch(
            status,
            FFMPEG,
            FFMPEG_ZIP,
            "checksums.sha256",
            "2 of 2: ffmpeg",
        )?;
        status.step = "Unpacking ffmpeg".into();
        status.save();
        let mut unpack = Command::new(system("tar.exe"));
        unpack
            .arg("-xf")
            .arg(&zip)
            .args(["--strip-components", "2", "-C"])
            .arg(parts())
            .args(["*/bin/ffmpeg.exe", "*/bin/ffprobe.exe"]);
        output(&mut unpack).ok_or("Couldn't unpack ffmpeg.")?;
        for name in ["ffmpeg.exe", "ffprobe.exe"] {
            put_in_place(&parts().join(name), &folder().join(name))?;
        }
        status.ffmpeg = unix_now();
    }
    Ok(())
}

/// yt-dlp replaces itself, and checks what it got. Returns whether it is another one now.
fn update_yt_dlp() -> bool {
    let changed = || std::fs::metadata(yt_dlp()).and_then(|m| m.modified()).ok();
    let before = changed();
    let mut c = Command::new(yt_dlp());
    let done = output(c.args(["--ignore-config", "-U"])).is_some();
    done && changed() != before
}

fn put_in_place(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::rename(from, to).map_err(|e| format!("Couldn't save {}: {e}", to.display()))
}

fn system(name: &str) -> PathBuf {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    PathBuf::from(dir).join("System32").join(name)
}

/// What a program says, if it went well.
fn output(command: &mut Command) -> Option<String> {
    let mut run = run_leashed(command).ok()?;
    // Nobody reads the errors, and a full pipe would hold it up.
    if let Some(mut e) = run.child.stderr.take() {
        std::thread::spawn(move || std::io::copy(&mut e, &mut std::io::sink()));
    }
    let mut out = Vec::new();
    run.child.stdout.take()?.read_to_end(&mut out).ok()?;
    let ok = run.child.wait().ok()?.success();
    ok.then(|| String::from_utf8_lossy(&out).into_owned())
}

fn curl() -> Command {
    let mut c = Command::new(system("curl.exe"));
    c.args(["-sSL", "--fail", "--proto", "=https", "--retry", "2"])
        .args(["--connect-timeout", "20"]);
    c
}

/// Downloads a file and compares it with the checksum on the same page.
fn fetch(
    status: &mut Status,
    page: &str,
    name: &str,
    sums: &str,
    step: &str,
) -> Result<PathBuf, String> {
    let offline = "Couldn't reach GitHub. Check your internet connection.";
    status.step = step.into();
    status.save();
    let sums = output(curl().arg(format!("{page}/{sums}"))).ok_or(offline)?;
    let expected = sum_of(&sums, name).ok_or("The checksum is missing.")?;
    let address = format!("{page}/{name}");
    let headers = output(curl().arg("-I").arg(&address)).unwrap_or_default();
    status.total = length(&headers);

    let to = parts().join(name);
    let mut run =
        run_leashed(curl().arg("-o").arg(&to).arg(&address)).map_err(|e| e.to_string())?;
    let ok = loop {
        if let Some(s) = run.child.try_wait().map_err(|e| e.to_string())? {
            break s.success();
        }
        if told_to_stop(WORK) {
            return Err("Stopped.".into());
        }
        status.done = std::fs::metadata(&to).map_or(0, |m| m.len());
        status.save();
        std::thread::sleep(Duration::from_millis(300));
    };
    if !ok {
        return Err(offline.into());
    }
    status.step = "Checking the download".into();
    (status.done, status.total) = (0, 0);
    status.save();
    let mut hash = Command::new(system("certutil.exe"));
    let said = output(hash.arg("-hashfile").arg(&to).arg("SHA256")).unwrap_or_default();
    let same = said.lines().any(|l| l.replace(' ', "") == expected);
    same.then_some(to)
        .ok_or_else(|| "The download was damaged. Try again.".into())
}

/// Lines like `<sum>  <file>`.
fn sum_of(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        let (sum, file) = (parts.next()?, parts.next()?);
        let fits = file.trim_start_matches('*') == name && sum.len() == 64;
        fits.then(|| sum.to_lowercase())
    })
}

/// The size in the last headers, after the redirects.
fn length(headers: &str) -> u64 {
    let of = |l: &str| {
        let (name, value) = l.split_once(':')?;
        let fits = name.eq_ignore_ascii_case("content-length");
        fits.then(|| value.trim().parse().ok())?
    };
    headers.lines().filter_map(of).next_back().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_checksum_of_the_right_file() {
        let sum = "A".repeat(64);
        let sums = format!("{}  yt-dlp\n{sum}  yt-dlp.exe\n", "b".repeat(64));
        assert_eq!(sum_of(&sums, "yt-dlp.exe"), Some("a".repeat(64)));
        assert_eq!(sum_of(&sums, "yt-dlp_x86.exe"), None);
        assert_eq!(sum_of("abc yt-dlp.exe", "yt-dlp.exe"), None);
    }

    #[test]
    fn the_size_is_the_one_after_the_redirects() {
        let headers = "HTTP/1.1 302\r\nContent-Length: 0\r\n\r\nHTTP/1.1 200\r\n\
                       content-length: 23676803\r\n";
        assert_eq!(length(headers), 23676803);
        assert_eq!(length(""), 0);
    }
}
