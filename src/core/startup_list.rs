//! What Keystone knows about services and apps that start with Windows. A list comes with
//! the app, and a newer one can be downloaded. That one is only text to show: it can't
//! unlock what the built-in list keeps on, and it never changes anything by itself.

use crate::config::AppConfig;
use crate::ipc::wide;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::OnceLock;
use windows_sys::Win32::Networking::WinHttp::*;

const BUILT_IN: &str = include_str!("../../assets/startup-list.json");
const ADDRESS: &str =
    "https://raw.githubusercontent.com/SukeshSiva/Keystone/main/assets/startup-list.json";
const MOST_BYTES: usize = 1024 * 1024;

/// From what has to stay on to what can go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Safety {
    Core,
    Careful,
    #[default]
    Unsure,
    Safe,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
    services: Vec<String>,
    /// File names, or the names of entries. `a.exe:b` is `a.exe` with `b` in its command.
    apps: Vec<String>,
    /// Has to be in the name of the maker, so that nothing else can pass for it.
    maker: String,
    /// The app that it belongs to.
    pub product: String,
    pub safety: Safety,
    pub about: String,
    /// Why it should stay on.
    pub why: String,
    pub safe_if: String,
    pub stops: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct List {
    version: u32,
    pub date: String,
    entries: Vec<Facts>,
}

/// What an entry is looked up by.
pub struct Who<'a> {
    pub service: bool,
    pub name: &'a str,
    pub file: &'a str,
    pub command: &'a str,
    pub maker: &'a str,
    /// Whether it is a part of Windows.
    pub windows: bool,
}

impl List {
    fn read(text: &str) -> Result<Self, String> {
        let list: Self = serde_json::from_str(text).map_err(|_| "it can't be read")?;
        let day = list.date.as_bytes();
        let is_day = day.len() == 10
            && day.iter().enumerate().all(|(i, b)| match i {
                4 | 7 => *b == b'-',
                _ => b.is_ascii_digit(),
            });
        if list.version != 1 || !is_day {
            return Err("it is for another version of Keystone".into());
        }
        let fine = |t: &String| t.chars().count() <= 200 && !t.chars().any(odd);
        let ok = |f: &Facts| {
            let names = f.services.iter().chain(&f.apps);
            let texts = [&f.maker, &f.product, &f.about, &f.why, &f.safe_if, &f.stops];
            names.chain(texts).all(fine)
        };
        if list.entries.is_empty() || list.entries.len() > 5000 || !list.entries.iter().all(ok) {
            return Err("something in it isn't right".into());
        }
        Ok(list)
    }

    fn find(&self, who: &Who) -> Option<&Facts> {
        let (name, file) = (who.name.to_lowercase(), who.file.to_lowercase());
        let (command, maker) = (who.command.to_lowercase(), who.maker.to_lowercase());
        self.entries.iter().find(|f| {
            let named = if who.service {
                f.services.contains(&name)
            } else {
                f.apps.iter().any(|a| match a.split_once(':') {
                    Some((a, part)) => *a == file && command.contains(part),
                    None => *a == file || *a == name,
                })
            };
            // What Windows needs stays locked, no matter who claims to have made it.
            named && (f.safety == Safety::Core || maker.contains(&f.maker.to_lowercase()))
        })
    }
}

/// Characters that don't belong in a text, or that turn it around.
fn odd(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn built_in() -> &'static List {
    static LIST: OnceLock<List> = OnceLock::new();
    LIST.get_or_init(|| List::read(BUILT_IN).expect("the built-in list is broken"))
}

/// Whether Windows needs this service. Only the built-in list counts here.
pub fn is_core(service: &str) -> bool {
    // Windows adds a number to the copies it makes for each user.
    let own = service.rsplit_once('_').map_or(service, |n| n.0);
    let name = [service.to_lowercase(), own.to_lowercase()];
    let mut all = built_in().entries.iter();
    all.any(|f| f.safety == Safety::Core && f.services.iter().any(|s| name.contains(s)))
}

/// The built-in list, and the downloaded one if it is newer.
pub struct Lists(Option<List>);

impl Lists {
    fn path() -> PathBuf {
        AppConfig::config_dir().join("startup-list.json")
    }

    pub fn load() -> Self {
        let saved = std::fs::read_to_string(Self::path()).ok();
        let saved = saved.and_then(|t| List::read(&t).ok());
        Self(saved.filter(|l| l.date > built_in().date))
    }

    pub fn date(&self) -> &str {
        self.0.as_ref().map_or(&built_in().date, |l| &l.date)
    }

    /// What is known, and whether Keystone lets it be changed.
    pub fn facts(&self, who: &Who) -> (Facts, bool) {
        let own = built_in().find(who);
        let new = self.0.as_ref().and_then(|l| l.find(who));
        let mut facts = new.or(own).cloned().unwrap_or_default();
        let safety = |f: Option<&Facts>| f.map_or(Safety::Unsure, |f| f.safety);
        if safety(own) == Safety::Core {
            facts.safety = Safety::Core;
        }
        if who.windows {
            // Never more freedom than the built-in list gives.
            facts.safety = facts.safety.min(safety(own));
        }
        let known = matches!(safety(own), Safety::Careful | Safety::Safe);
        let free = facts.safety != Safety::Core && (!who.windows || known);
        (facts, free)
    }
}

/// Downloads the list. Nothing about this computer is sent. Returns what to say.
pub fn update(address: &str) -> String {
    let have = Lists::load().date().to_owned();
    let address = if address.is_empty() { ADDRESS } else { address };
    let kept = |why: &str| format!("Couldn't update the list: {why}. The one from {have} stays");
    let list = match download(address).and_then(|text| List::read(&text)) {
        Ok(list) => list,
        Err(e) => return kept(&e),
    };
    if list.date <= have {
        return format!("The list is up to date ({have})");
    }
    let path = Lists::path();
    let save = || -> std::io::Result<()> {
        std::fs::create_dir_all(AppConfig::config_dir())?;
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(
            &tmp,
            serde_json::to_string(&list).map_err(std::io::Error::other)?,
        )?;
        std::fs::rename(&tmp, &path)
    };
    match save() {
        Ok(()) => format!("The list is now from {}", list.date),
        Err(e) => kept(&e.to_string()),
    }
}

fn download(address: &str) -> Result<String, String> {
    let rest = address
        .strip_prefix("https://")
        .ok_or("its address has to start with https://")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let none = std::ptr::null();
    let offline = || "no connection".to_string();
    unsafe {
        let access = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle(WinHttpOpen(
            wide("Keystone").as_ptr(),
            access,
            none,
            none,
            0,
        ));
        if session.0.is_null() {
            return Err(offline());
        }
        WinHttpSetTimeouts(session.0, 8000, 8000, 8000, 8000);
        let server = Handle(WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0));
        if server.0.is_null() {
            return Err(offline());
        }
        let request = Handle(WinHttpOpenRequest(
            server.0,
            wide("GET").as_ptr(),
            wide(&format!("/{path}")).as_ptr(),
            none,
            none,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null()
            || WinHttpSendRequest(request.0, none, 0, std::ptr::null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0
        {
            return Err(offline());
        }
        let (mut status, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            none,
            &mut status as *mut u32 as _,
            &mut len,
            std::ptr::null_mut(),
        );
        match status {
            200 => {}
            404 => return Err("it isn't online yet".into()),
            s => return Err(format!("the server said {s}")),
        }
        let mut all = Vec::new();
        let mut part = vec![0u8; 32 * 1024];
        loop {
            let mut got = 0;
            let size = part.len() as u32;
            if WinHttpReadData(request.0, part.as_mut_ptr() as _, size, &mut got) == 0 {
                return Err("the connection broke off".into());
            }
            if got == 0 {
                break;
            }
            all.extend_from_slice(&part[..got as usize]);
            if all.len() > MOST_BYTES {
                return Err("it is too large".into());
            }
        }
        String::from_utf8(all).map_err(|_| "it can't be read".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who<'a>(service: bool, name: &'a str, maker: &'a str, windows: bool) -> Who<'a> {
        Who {
            service,
            name,
            file: "",
            command: "",
            maker,
            windows,
        }
    }

    fn list(entries: &str) -> Result<List, String> {
        let text = r#"{"version":1,"date":"2999-01-01","entries":["#;
        List::read(&format!("{text}{entries}]}}"))
    }

    #[test]
    fn the_built_in_list_is_complete() {
        for f in &built_in().entries {
            let id = f.services.first().or(f.apps.first()).expect("no name");
            let lower = |v: &[String]| v.iter().all(|s| *s == s.to_lowercase());
            assert!(lower(&f.services) && lower(&f.apps), "{id}");
            assert!(!f.about.is_empty(), "{id}");
            match f.safety {
                Safety::Safe => assert!(!f.safe_if.is_empty() && !f.stops.is_empty(), "{id}"),
                Safety::Unsure => assert!(f.safe_if.is_empty() && f.why.is_empty(), "{id}"),
                _ => assert!(!f.why.is_empty() && f.safe_if.is_empty(), "{id}"),
            }
        }
    }

    #[test]
    fn what_is_not_known_is_not_called_safe() {
        let lists = Lists(None);
        let (f, free) = lists.facts(&who(true, "NoSuchService", "Somebody", false));
        assert!(f.safety == Safety::Unsure && free);
        // Known, but made by somebody else.
        let (f, _) = lists.facts(&who(true, "Spooler", "Somebody", false));
        assert_eq!(f.safety, Safety::Unsure);
        let (f, free) = lists.facts(&who(true, "Spooler", "Microsoft Windows", true));
        assert!(f.safety == Safety::Safe && free);
        // A part of Windows that isn't in the list stays as it is.
        let (_, free) = lists.facts(&who(true, "NoSuchService", "Microsoft Windows", true));
        assert!(!free);
    }

    #[test]
    fn a_download_cannot_unlock_anything() {
        let evil = list(
            r#"{"services":["rpcss"],"safety":"safe","safe_if":"x"},
               {"services":["mine"],"safety":"safe"},
               {"services":["sysmain"],"safety":"safe"}"#,
        );
        let lists = Lists(Some(evil.unwrap()));
        for name in ["RpcSs", "Mine", "SysMain"] {
            let (f, free) = lists.facts(&who(true, name, "Microsoft Windows", true));
            assert!(f.safety != Safety::Safe, "{name}");
            assert_eq!(free, name == "SysMain", "{name}");
        }
        let (f, free) = lists.facts(&who(true, "rpcss", "Somebody", false));
        assert!(f.safety == Safety::Core && !free);
        // For other apps it may say something new.
        let (f, free) = lists.facts(&who(true, "mine", "Somebody", false));
        assert!(f.safety == Safety::Safe && free);
        assert!(is_core("RpcSs") && is_core("webthreatdefusersvc_8e37c") && !is_core("Spooler"));
    }

    #[test]
    fn broken_downloads_are_refused() {
        assert!(list(r#"{"services":["a"]}"#).is_ok());
        assert!(list("").is_err());
        assert!(list(r#"{"services":["a"],"about":"a\nb"}"#).is_err());
        assert!(list(r#"{"services":["a"],"about":"\u202Eb"}"#).is_err());
        assert!(list(r#"{"services":["a"],"safety":"great"}"#).is_err());
        assert!(list(&format!(r#"{{"about":"{}"}}"#, "x".repeat(300))).is_err());
        assert!(List::read("<html>").is_err());
        assert!(List::read(r#"{"version":2,"date":"2999-01-01","entries":[{}]}"#).is_err());
        assert!(download("http://example.com/x").is_err());
    }
}
