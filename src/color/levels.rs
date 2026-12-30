//! The brightness each monitor was last set to, kept in a file so that nobody has to ask
//! the monitor for it. A question can hold up the whole desktop for a moment.

use super::monitors::Control;
use crate::config::AppConfig;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type Levels = BTreeMap<String, Control>;

fn path() -> PathBuf {
    AppConfig::config_dir().join("brightness.json")
}

/// By the id of the monitor.
pub fn load() -> Levels {
    read(&path())
}

/// Adds these to what is known.
pub fn remember(new: Levels) {
    if let Err(e) = add(&path(), new) {
        AppConfig::log(&format!("Saving the brightness failed: {e}"));
    }
}

fn read(path: &Path) -> Levels {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut all: Levels = serde_json::from_str(&text).unwrap_or_default();
    all.retain(|_, c| c.max > 0 && c.now <= c.max);
    all
}

fn add(path: &Path, new: Levels) -> std::io::Result<()> {
    let mut all = read(path);
    let before = all.clone();
    all.extend(new);
    if all == before {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(&all)?)
}

/// Moves a monitor down to `percent`, unless it is darker already.
pub fn dimmed(c: Control, percent: u32) -> Control {
    let low = (c.max * percent).div_ceil(100);
    Control {
        now: c.now.min(low),
        ..c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimming_never_brightens() {
        let at = |now, max| dimmed(Control { now, max }, 10).now;
        assert_eq!([at(100, 100), at(255, 255), at(4, 100)], [10, 26, 4]);
    }

    #[test]
    fn levels_are_kept_per_monitor() {
        let path = std::env::temp_dir().join(format!("keystone-{}.json", std::process::id()));
        let one = |id: &str, now| Levels::from([(id.to_owned(), Control { now, max: 100 })]);
        assert!(read(&path).is_empty());
        add(&path, one("a", 40)).unwrap();
        add(&path, one("b", 70)).unwrap();
        add(&path, one("a", 30)).unwrap();
        let all = read(&path);
        assert_eq!((all["a"].now, all["b"].now), (30, 70));
        std::fs::write(&path, r#"{"a":{"now":5,"max":0},"b":{"now":1,"max":9}}"#).unwrap();
        assert_eq!(read(&path).len(), 1, "nonsense is left out");
        let _ = std::fs::remove_file(&path);
    }
}
