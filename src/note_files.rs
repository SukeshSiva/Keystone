//! Keeps each sticky note as a Markdown file in a folder the user picked.
//!
//! `notes.json` stays the app's own copy, so notes survive a missing folder. A file
//! that was edited elsewhere is read back, and never overwritten.

use crate::config::AppConfig;
use crate::ipc::wide;
use crate::notes::Note;
use std::io;
use std::path::{Path, PathBuf};
use windows_sys::Win32::UI::Shell::{
    SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE,
    SHFILEOPSTRUCTW,
};

const ARCHIVE: &str = "Archive";

/// In its own file, since several processes save the main settings.
fn setting() -> PathBuf {
    AppConfig::config_dir().join("notes-folder.txt")
}

/// The chosen folder, or `None` if the user hasn't been asked yet.
pub fn folder() -> Option<PathBuf> {
    let raw = std::fs::read_to_string(setting()).ok()?;
    let raw = raw.trim();
    (!raw.is_empty()).then(|| PathBuf::from(raw))
}

pub fn set_folder(folder: &Path) -> io::Result<()> {
    std::fs::create_dir_all(AppConfig::config_dir())?;
    std::fs::write(setting(), folder.to_string_lossy().as_bytes())
}

/// FNV-1a: has to stay the same between versions, as it is saved.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A file name (without extension) from the first line of a note.
fn base_name(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    let line = line
        .unwrap_or("")
        .trim_start_matches(['#', '-', '*', '>', ' ']);
    let clean: String = line
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = clean.chars().take(60).collect();
    let name = short.trim_matches([' ', '.']);
    let stem = name.split('.').next().unwrap_or("").trim().to_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()))
    };
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || numbered("COM")
        || numbered("LPT");
    if name.is_empty() {
        "Note".into()
    } else if reserved {
        format!("Note {name}")
    } else {
        name.into()
    }
}

/// `name` without the " (2)" that keeps it apart from another file.
fn without_number(name: &str) -> &str {
    if let Some((base, n)) = name.strip_suffix(')').and_then(|s| s.rsplit_once(" (")) {
        if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
            return base;
        }
    }
    name
}

/// A path in `dir` that is free, or that is `own` in other capitals.
fn free_path(dir: &Path, base: &str, own: Option<&Path>) -> PathBuf {
    let same = |p: &Path| {
        own.is_some_and(|o| {
            o.to_string_lossy().to_lowercase() == p.to_string_lossy().to_lowercase()
        })
    };
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{base}.md")),
            n => dir.join(format!("{base} ({n}).md")),
        })
        .find(|p| !p.exists() || same(p))
        .expect("some number is free")
}

fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    // Renaming doesn't work between drives.
    std::fs::rename(from, to).or_else(|_| {
        std::fs::copy(from, to)?;
        std::fs::remove_file(from)
    })
}

fn dir_of(folder: &Path, note: &Note) -> PathBuf {
    if note.archived {
        folder.join(ARCHIVE)
    } else {
        folder.to_path_buf()
    }
}

fn relative(folder: &Path, path: &Path) -> String {
    path.strip_prefix(folder)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

fn read(path: &Path) -> io::Result<String> {
    let raw = std::fs::read_to_string(path)?;
    Ok(raw.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

/// Brings a note and its file in line. Returns whether the note's text was
/// replaced by an edit made in the file.
pub fn sync(note: &mut Note, folder: &Path) -> io::Result<bool> {
    let mut imported = false;
    let mut old = (!note.file.is_empty())
        .then(|| folder.join(&note.file))
        .filter(|p| p.is_file());
    if let Some(path) = &old {
        let on_disk = read(path)?;
        if hash(&on_disk) != note.synced && on_disk != note.text {
            if hash(&note.text) == note.synced {
                note.synced = hash(&on_disk);
                note.text = on_disk;
                imported = true;
            } else {
                // Changed in both places: leave that file, and save this text as another.
                old = None;
                note.file.clear();
            }
        }
    }
    if note.text.trim().is_empty() {
        return Ok(imported);
    }

    let dir = dir_of(folder, note);
    let base = base_name(&note.text);
    let keeps_name = old.as_ref().is_some_and(|p| {
        let stem = p.file_stem().unwrap_or_default().to_string_lossy();
        p.parent() == Some(dir.as_path()) && (*stem == base || without_number(&stem) == base)
    });
    let path = match &old {
        Some(p) if keeps_name => p.clone(),
        _ => {
            std::fs::create_dir_all(&dir)?;
            let path = free_path(&dir, &base, old.as_deref());
            if let Some(p) = &old {
                move_file(p, &path)?;
            }
            path
        }
    };
    note.file = relative(folder, &path);
    let now = hash(&note.text);
    if old.is_none() || now != note.synced {
        std::fs::write(&path, &note.text)?;
        note.synced = now;
    }
    Ok(imported)
}

/// Takes a note's file along to another folder.
pub fn relocate(note: &mut Note, from: &Path, to: &Path) {
    let old = from.join(&note.file);
    if note.file.is_empty() || !old.is_file() {
        note.file.clear();
        return;
    }
    let dir = dir_of(to, note);
    let stem = old.file_stem().unwrap_or_default().to_string_lossy();
    let path = free_path(&dir, without_number(&stem), None);
    let moved = std::fs::create_dir_all(&dir).and_then(|_| move_file(&old, &path));
    match moved {
        Ok(()) => note.file = relative(to, &path),
        Err(e) => {
            AppConfig::log(&format!("Moving a note file failed: {e}"));
            note.file.clear(); // Written again in the new folder.
        }
    }
}

/// Moves a note's file to the Recycle Bin. Pumps messages.
pub fn recycle(path: &Path) {
    if !path.is_file() {
        return;
    }
    let mut from = wide(&path.to_string_lossy());
    from.push(0); // A list, ended by an empty name.
    unsafe {
        let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
        op.wFunc = FO_DELETE;
        op.pFrom = from.as_ptr();
        op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16;
        let code = SHFileOperationW(&mut op);
        if code != 0 {
            AppConfig::log(&format!("Recycling a note file failed: {code}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keystone-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn note(text: &str) -> Note {
        Note {
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn names_come_from_the_first_line() {
        assert_eq!(base_name("\n# Plans: a/b?\nmore"), "Plans a b");
        assert_eq!(base_name("..."), "Note");
        assert_eq!(base_name("con"), "Note con");
        assert_eq!(base_name("COM1.txt"), "Note COM1.txt");
        assert_eq!(base_name(&"é".repeat(90)).chars().count(), 60);
        assert_eq!(without_number("Milk (2)"), "Milk");
        assert_eq!(without_number("Milk (two)"), "Milk (two)");
    }

    #[test]
    fn never_overwrites_another_file() {
        let dir = temp("other");
        std::fs::write(dir.join("Milk.md"), "someone else's").unwrap();
        let mut n = note("Milk");
        sync(&mut n, &dir).unwrap();
        assert_eq!(n.file, "Milk (2).md");
        assert_eq!(
            std::fs::read_to_string(dir.join("Milk.md")).unwrap(),
            "someone else's"
        );
        n.text = "Milk\nand eggs".into();
        sync(&mut n, &dir).unwrap();
        assert_eq!(n.file, "Milk (2).md");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn follows_title_and_archive() {
        let dir = temp("move");
        let mut n = note("milk");
        sync(&mut n, &dir).unwrap();
        n.text = "Milk".into();
        sync(&mut n, &dir).unwrap();
        assert_eq!(n.file, "Milk.md");
        n.archived = true;
        sync(&mut n, &dir).unwrap();
        assert!(dir.join("Archive/Milk.md").is_file() && !dir.join("Milk.md").exists());
        n.archived = false;
        sync(&mut n, &dir).unwrap();
        assert!(dir.join("Milk.md").is_file() && !dir.join("Archive/Milk.md").exists());

        let to = temp("move-to");
        relocate(&mut n, &dir, &to);
        sync(&mut n, &to).unwrap();
        assert!(to.join("Milk.md").is_file() && !dir.join("Milk.md").exists());
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(to).unwrap();
    }

    #[test]
    fn edits_made_in_the_file_win_or_are_kept() {
        let dir = temp("edit");
        let mut n = note("Milk");
        sync(&mut n, &dir).unwrap();
        std::fs::write(dir.join("Milk.md"), "Milk\r\nfrom Obsidian").unwrap();
        assert!(sync(&mut n, &dir).unwrap());
        assert_eq!(n.text, "Milk\nfrom Obsidian");
        assert!(!sync(&mut n, &dir).unwrap());

        std::fs::write(dir.join("Milk.md"), "Milk\nthere").unwrap();
        n.text = "Milk\nhere".into();
        assert!(!sync(&mut n, &dir).unwrap());
        assert_eq!(
            std::fs::read_to_string(dir.join("Milk.md")).unwrap(),
            "Milk\nthere"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join(&n.file)).unwrap(),
            "Milk\nhere"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
