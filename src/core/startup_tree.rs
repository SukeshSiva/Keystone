//! Puts the startup entries of one app together: the app first, and its services under it.

use super::startup::{Entry, Kind, Setting};
use super::startup_list::Safety;
use std::collections::HashMap;
use std::path::Path;

const WINDOWS_TASKS: &str = "Windows' own tasks";

/// Entries that belong together, as places in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub title: String,
    /// The entry of the app itself. Without one, the title is only a heading.
    pub app: Option<usize>,
    pub parts: Vec<usize>,
    /// That of the entry that should stay on the most.
    pub safety: Safety,
}

impl Tree {
    pub fn all(&self) -> impl Iterator<Item = usize> + '_ {
        self.app.into_iter().chain(self.parts.iter().copied())
    }
}

pub fn trees(list: &[Entry]) -> Vec<Tree> {
    // Every entry points to another one of its app, or to itself.
    let mut up: Vec<usize> = (0..list.len()).collect();
    fn top(up: &[usize], mut i: usize) -> usize {
        while up[i] != i {
            i = up[i];
        }
        i
    }
    let mut join = |a: usize, b: usize| {
        let (a, b) = (top(&up, a), top(&up, b));
        up[a.max(b)] = a.min(b);
    };

    let products: Vec<String> = list.iter().map(product).collect();
    let mut first: HashMap<String, usize> = HashMap::new();
    for (i, e) in list.iter().enumerate() {
        let mut keys = Vec::new();
        if !products[i].is_empty() {
            keys.push(format!("product {}", products[i]));
        }
        // The same name from the same maker, like an app that is in two places.
        if !e.maker.windows {
            let maker = e.maker.name.split(' ').next().unwrap_or("");
            keys.push(format!("name {} {}", plain(maker), plain(&e.name)));
        }
        for k in keys {
            join(*first.entry(k).or_insert(i), i);
        }
    }
    let homes: Vec<Option<String>> = list.iter().map(home).collect();
    for (a, x) in homes.iter().enumerate() {
        for (b, y) in homes.iter().enumerate().skip(a + 1) {
            // Two that are known to be of different apps stay apart.
            let (p, q) = (&products[a], &products[b]);
            let differ = !p.is_empty() && !q.is_empty() && p != q;
            if let (Some(x), Some(y), false) = (x, y, differ) {
                if x.starts_with(y.as_str()) || y.starts_with(x.as_str()) {
                    join(a, b);
                }
            }
        }
    }

    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); list.len()];
    for i in 0..list.len() {
        groups[top(&up, i)].push(i);
    }
    let mut all: Vec<Tree> = groups
        .into_iter()
        .filter(|g| !g.is_empty())
        .map(|g| tree(list, &products, g))
        .collect();
    all.sort_by_key(|t| t.title.to_lowercase());
    all
}

fn tree(list: &[Entry], products: &[String], mut group: Vec<usize>) -> Tree {
    let is_app = |i: &usize| matches!(list[*i].kind, Kind::App | Kind::StoreApp);
    let mut apps = group.iter().copied().filter(is_app);
    let app = match (group.len(), apps.next(), apps.next()) {
        (1, ..) => Some(group[0]),
        (_, one, None) => one,
        // Which of them is the app can't be told.
        _ => None,
    };
    let known = group.iter().map(|i| &products[*i]).find(|p| !p.is_empty());
    let title = match (known, app) {
        (Some(p), _) if group.len() > 1 => p.clone(),
        (_, Some(i)) => short_name(&list[i]),
        _ => short_name(&list[group[0]]),
    };
    let safety = group.iter().map(|i| list[*i].facts.safety).min();
    group.retain(|i| Some(*i) != app);
    group.sort_by_key(|i| (list[*i].kind != Kind::Service, list[*i].name.to_lowercase()));
    Tree {
        title,
        app,
        parts: group,
        safety: safety.unwrap_or_default(),
    }
}

fn product(e: &Entry) -> String {
    match &e.now {
        Setting::Task { path, .. } if e.maker.windows && path.starts_with("\\Microsoft\\") => {
            WINDOWS_TASKS.into()
        }
        _ => e.facts.product.clone(),
    }
}

fn plain(s: &str) -> String {
    let letters = s.chars().filter(|c| c.is_alphanumeric());
    letters.collect::<String>().to_lowercase()
}

/// The folder of its app, ending in a backslash. `None` for folders that many apps share.
pub(super) fn home(e: &Entry) -> Option<String> {
    if e.maker.windows {
        return None;
    }
    if let Setting::Package { family, .. } = &e.now {
        return Some(format!("store\\{}\\", family.to_lowercase()));
    }
    // What only runs other programs isn't the app.
    if e.maker.name.starts_with("Runs through") {
        return None;
    }
    home_of(e.file()?.parent()?)
}

fn home_of(folder: &Path) -> Option<String> {
    let path = folder.to_string_lossy().to_lowercase() + "\\";
    let after = |base: &str| path.find(base).map(|i| &path[i + base.len()..]);
    if let Some(rest) = after("\\windowsapps\\") {
        // Name_version_kind__maker, and the family is Name_maker.
        let full = rest.split('\\').next()?;
        let (name, maker) = (full.split('_').next()?, full.rsplit('_').next()?);
        return Some(format!("store\\{name}_{maker}\\"));
    }
    let shared = [
        "common files\\",
        "microsoft\\",
        "programs\\",
        "package cache\\",
    ];
    let bases = [
        "\\program files\\",
        "\\program files (x86)\\",
        "\\programdata\\",
        "\\appdata\\local\\programs\\",
        "\\appdata\\local\\",
        "\\appdata\\roaming\\",
    ];
    let rest = bases.iter().find_map(|b| after(b))?;
    (!rest.is_empty() && !shared.iter().any(|s| rest.starts_with(s))).then(|| path.clone())
}

/// Its name without the numbers that some apps put at the end.
pub fn short_name(e: &Entry) -> String {
    let name = e.name.split('{').next().unwrap_or(&e.name);
    let name = name.split("-S-1-").next().unwrap_or(name);
    let name = match name.rsplit_once('_') {
        Some((n, id)) if id.len() >= 4 && id.bytes().all(|b| b.is_ascii_hexdigit()) => n,
        _ => name,
    };
    match name.trim() {
        "" => e.name.clone(),
        n => n.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::startup::tests::entry;

    fn titles(list: &[Entry]) -> Vec<(String, Option<usize>, usize)> {
        let all = trees(list).into_iter();
        all.map(|t| (t.title.clone(), t.app, t.parts.len()))
            .collect()
    }

    #[test]
    fn an_app_comes_with_its_services() {
        let list = [
            entry(
                Kind::Service,
                "Hub Updater",
                "C:\\Program Files\\Hub\\up.exe",
            ),
            entry(Kind::App, "Hub", "C:\\Program Files\\Hub\\tray\\hub.exe"),
            entry(Kind::App, "Other", "C:\\Program Files\\Hubby\\hub.exe"),
            entry(Kind::App, "A", "C:\\Program Files\\Maker\\A\\a.exe"),
            entry(Kind::App, "B", "C:\\Program Files\\Maker\\B\\b.exe"),
            entry(Kind::Service, "X", "C:\\Program Files\\Common Files\\x.exe"),
            entry(Kind::Service, "Y", "C:\\Program Files\\Common Files\\y.exe"),
        ];
        let t = titles(&list);
        assert_eq!(t.len(), 6, "{t:?}");
        assert!(t.contains(&("Hub".into(), Some(1), 1)), "{t:?}");
    }

    #[test]
    fn a_tree_is_as_safe_as_its_most_important_part() {
        let mut list = [
            entry(Kind::App, "Net", "C:\\Program Files\\Net\\tray.exe"),
            entry(Kind::Service, "Net", "C:\\Program Files\\Net\\net.exe"),
        ];
        list[0].facts.safety = Safety::Safe;
        list[1].facts.safety = Safety::Careful;
        assert_eq!(trees(&list)[0].safety, Safety::Careful);
        list[1].facts.safety = Safety::Unsure;
        assert_eq!(trees(&list)[0].safety, Safety::Unsure);
    }

    #[test]
    fn an_app_that_is_there_twice_has_a_heading() {
        let list = [
            entry(Kind::App, "Twice", "C:\\Program Files\\Twice\\a.exe"),
            entry(Kind::App, "Twice", "D:\\x\\a.exe"),
        ];
        assert_eq!(titles(&list), [("Twice".into(), None, 2)]);
    }

    #[test]
    fn long_numbers_are_left_out_of_names() {
        let short = |n: &str| short_name(&entry(Kind::App, n, "x"));
        assert_eq!(short("EdgeAutoLaunch_E9502C1683E17728"), "EdgeAutoLaunch");
        assert_eq!(short("Updater160{6AB8-1}"), "Updater160");
        assert_eq!(
            short("OneDrive Startup Task-S-1-5-21-1"),
            "OneDrive Startup Task"
        );
        assert_eq!(short("My_App"), "My_App");
    }

    #[test]
    fn store_folders_and_families_match() {
        let f = |p: &str| home_of(Path::new(p));
        let app = "C:\\Program Files\\WindowsApps\\Claude_1.2_x64__pz\\app";
        assert_eq!(f(app).as_deref(), Some("store\\claude_pz\\"));
        assert_eq!(f("C:\\Program Files\\Common Files\\A"), None);
        assert_eq!(f("C:\\Users\\me\\AppData\\Local"), None);
    }
}
