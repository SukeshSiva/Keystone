//! Reads the Markdown in a note, the way Obsidian shows it while you write. Only tells how
//! each part looks, so the text itself is never touched.

use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    /// 1 to 6, or 0 for normal text.
    pub heading: u8,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub highlight: bool,
    pub code: bool,
    pub link: bool,
    pub tag: bool,
    /// Less important, like a done task or a quote mark.
    pub dim: bool,
    /// A bullet, a number or the box of a task.
    pub bullet: bool,
    /// Only there to format something else, so it is hidden unless the caret is in its line.
    pub mark: bool,
}

/// One line, without its line break.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// In bytes of the whole text.
    pub range: Range<usize>,
    /// Next to each other and without gaps, also in bytes of the whole text.
    pub parts: Vec<(Range<usize>, Style)>,
}

/// Looking for pairs in a longer line could take a while.
const LONGEST: usize = 4000;

pub fn read(text: &str) -> Vec<Line> {
    let mut fence: Option<&str> = None;
    let mut start = 0;
    let mut out = Vec::new();
    for line in text.split('\n') {
        let mut styles = vec![Style::default(); line.len()];
        let body = line.trim_start();
        let ticks = ["```", "~~~"].into_iter().find(|f| body.starts_with(f));
        match (fence, ticks) {
            (Some(open), Some(f)) if f == open && body.trim_end() == f => {
                fence = None;
                set(&mut styles, 0..line.len(), |s| {
                    (s.code, s.dim) = (true, true)
                });
            }
            (Some(_), _) => set(&mut styles, 0..line.len(), |s| s.code = true),
            (None, Some(f)) if !body[3..].contains('`') => {
                fence = Some(f);
                set(&mut styles, 0..line.len(), |s| {
                    (s.code, s.dim) = (true, true)
                });
            }
            _ => block(line, &mut styles),
        }
        out.push(Line {
            range: start..start + line.len(),
            parts: parts(&styles, start),
        });
        start += line.len() + 1;
    }
    out
}

fn set(styles: &mut [Style], range: Range<usize>, change: impl Fn(&mut Style)) {
    styles[range].iter_mut().for_each(change);
}

fn parts(styles: &[Style], start: usize) -> Vec<(Range<usize>, Style)> {
    let mut out: Vec<(Range<usize>, Style)> = Vec::new();
    for (i, style) in styles.iter().enumerate() {
        let i = start + i;
        match out.last_mut() {
            Some((range, last)) if last == style => range.end = i + 1,
            _ => out.push((i..i + 1, *style)),
        }
    }
    out
}

/// What the start of a line says about it, then the rest.
fn block(line: &str, styles: &mut [Style]) {
    let all = 0..line.len();
    let mut at = line.len() - line.trim_start().len();
    let body = &line[at..];

    if is_rule(body) {
        return set(styles, all, |s| s.dim = true);
    }
    let level = body.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&level) && body[level..].starts_with(' ') {
        set(styles, all, |s| s.heading = level as u8);
        set(styles, 0..at + level + 1, |s| s.mark = true);
        return inline(line, at + level + 1..line.len(), styles);
    }
    while line[at..].starts_with('>') {
        let end = at + 1 + line[at + 1..].starts_with(' ') as usize;
        set(styles, at..end, |s| s.dim = true);
        set(styles, end..line.len(), |s| s.italic = true);
        at = end;
    }
    if let Some((marker, task)) = list(&line[at..]) {
        set(styles, at..at + marker, |s| s.bullet = true);
        if let Some(done) = task {
            // The box says enough without its dash.
            let dash = line[at..].find('[').unwrap_or(0);
            set(styles, at..at + dash, |s| s.mark = true);
            if done {
                let rest = at + marker..line.len();
                set(styles, rest, |s| (s.dim, s.strike) = (true, true));
            }
        }
        at += marker;
    }
    inline(line, at..line.len(), styles);
}

fn is_rule(body: &str) -> bool {
    let marks: Vec<char> = body.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3 && "-*_".contains(marks[0]) && marks.iter().all(|c| *c == marks[0])
}

/// The length of a list marker, and for a task whether it is done.
fn list(body: &str) -> Option<(usize, Option<bool>)> {
    let dash = ["- ", "* ", "+ "].iter().any(|m| body.starts_with(m));
    let marker = if dash {
        2
    } else {
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        let rest = &body[digits..];
        let is_number =
            (1..=9).contains(&digits) && (rest.starts_with(". ") || rest.starts_with(") "));
        is_number.then_some(digits + 2)?
    };
    let task = match body[marker..].get(..4) {
        Some("[ ] ") => Some(false),
        Some("[x] " | "[X] ") => Some(true),
        _ => None,
    };
    Some((marker + if task.is_some() { 4 } else { 0 }, task))
}

/// Where the box of a task is in its line, without the brackets' surroundings.
pub fn task_box(line: &str) -> Option<Range<usize>> {
    let mut at = line.len() - line.trim_start().len();
    while line[at..].starts_with('>') {
        at += 1 + line[at + 1..].starts_with(' ') as usize;
    }
    let (marker, task) = list(&line[at..])?;
    task.map(|_| at + marker - 4..at + marker - 1)
}

const PAIRS: [(&str, fn(&mut Style)); 7] = [
    ("**", |s| s.bold = true),
    ("__", |s| s.bold = true),
    ("~~", |s| s.strike = true),
    ("==", |s| s.highlight = true),
    ("*", |s| s.italic = true),
    ("_", |s| s.italic = true),
    ("%%", |s| s.dim = true),
];

fn inline(line: &str, range: Range<usize>, styles: &mut [Style]) {
    if range.len() > LONGEST {
        return;
    }
    let end = range.end;
    let mut at = range.start;
    while at < end {
        let rest = &line[at..end];
        let Some(c) = rest.chars().next() else { return };
        let before = line[..at].chars().next_back();
        at += match c {
            '\\' if rest[1..].starts_with(|c: char| c.is_ascii_punctuation()) => {
                set(styles, at..at + 1, |s| s.mark = true);
                2
            }
            '`' => code(rest, at, styles),
            '[' | '!' => match link(rest) {
                Some(l) => {
                    set(styles, at..at + l.len, |s| s.mark = true);
                    let text = at + l.text.start..at + l.text.end;
                    set(styles, text.clone(), |s| (s.mark, s.link) = (false, true));
                    if !l.wiki {
                        inline(line, text, styles);
                    }
                    l.len
                }
                None => 1,
            },
            'h' if !before.is_some_and(char::is_alphanumeric) && address(rest) > 0 => {
                let len = address(rest);
                set(styles, at..at + len, |s| s.link = true);
                len
            }
            '#' if before.is_none_or(char::is_whitespace) => {
                let word = |c: char| c.is_alphanumeric() || "_-/".contains(c);
                let len = rest[1..].find(|c| !word(c)).unwrap_or(rest.len() - 1);
                // Only digits is a number, not a tag.
                if rest[1..1 + len].chars().any(|c| !c.is_ascii_digit()) {
                    set(styles, at..at + 1 + len, |s| s.tag = true);
                }
                1 + len
            }
            '*' | '_' | '~' | '=' | '%' => pair(line, at, end, before, styles),
            c => c.len_utf8(),
        };
    }
}

/// Text in backticks, which is shown as it is. Returns how far to go on.
fn code(rest: &str, at: usize, styles: &mut [Style]) -> usize {
    let ticks = |s: &str| s.bytes().take_while(|b| *b == b'`').count();
    let open = ticks(rest);
    let mut close = open;
    while let Some(i) = rest[close..].find('`') {
        close += i;
        let len = ticks(&rest[close..]);
        if len == open {
            set(styles, at..at + close + len, |s| {
                (s.code, s.mark) = (true, true)
            });
            set(styles, at + open..at + close, |s| s.mark = false);
            return close + len;
        }
        close += len;
    }
    open
}

/// Something between two equal marks. Returns how far to go on.
fn pair(line: &str, at: usize, end: usize, before: Option<char>, styles: &mut [Style]) -> usize {
    let rest = &line[at..end];
    let run = |s: &str, c: char| s.chars().take_while(|x| *x == c).count();
    let c = rest.chars().next().unwrap_or(' ');
    let marks = run(rest, c);
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    // `snake_case` stays as it is.
    let inside_word = c == '_' && word(before);
    let opens = !inside_word && rest[marks..].starts_with(|c: char| !c.is_whitespace());
    if !opens {
        return marks;
    }
    for (mark, change) in PAIRS {
        if !rest.starts_with(mark) {
            continue;
        }
        let len = mark.len();
        let mut from = marks;
        while let Some(i) = rest[from..].find(c) {
            let i = from + i;
            let closing = run(&rest[i..], c);
            let solid = !rest[..i].ends_with(char::is_whitespace);
            let ends = c != '_' || !word(rest[i + closing..].chars().next());
            // `*` can't be half of a `**`, but `***` ends both.
            let fits = closing == len || closing >= 3;
            if solid && ends && fits && closing >= len && !is_code(styles, at + i) {
                // The outer marks belong together, and what is left over to the inside.
                let close = i + closing - len;
                let inside = at + len..at + close;
                set(styles, at..at + close + len, change);
                set(styles, at..at + len, |s| s.mark = true);
                set(styles, at + close..at + close + len, |s| s.mark = true);
                inline(line, inside, styles);
                return close + len;
            }
            from = i + closing;
        }
    }
    marks
}

fn is_code(styles: &[Style], at: usize) -> bool {
    styles[at].code
}

struct Link {
    len: usize,
    text: Range<usize>,
    wiki: bool,
}

/// `[text](address)`, `![text](address)`, `[[note]]` or `[[note|text]]` at the start.
fn link(rest: &str) -> Option<Link> {
    let skip = rest.starts_with('!') as usize;
    let body = &rest[skip..];
    if let Some(inside) = body.strip_prefix("[[") {
        let end = inside.find("]]").filter(|end| *end > 0)?;
        let name = inside[..end].find('|').map_or(0, |i| i + 1);
        let start = skip + 2;
        return Some(Link {
            len: start + end + 2,
            text: start + name..start + end,
            wiki: true,
        });
    }
    let close = body.strip_prefix('[')?.find("](").filter(|i| *i > 0)? + 1;
    if body[1..close].contains(['[', ']']) {
        return None;
    }
    let end = close + 2 + body[close + 2..].find(')')?;
    Some(Link {
        len: skip + end + 1,
        text: skip + 1..skip + close,
        wiki: false,
    })
}

/// The length of a web address at the start, without the punctuation after it.
fn address(rest: &str) -> usize {
    let Some(scheme) = ["https://", "http://"]
        .iter()
        .find(|s| rest.starts_with(**s))
    else {
        return 0;
    };
    let stop = |c: char| c.is_whitespace() || "<>\"`".contains(c);
    let text = &rest[..rest.find(stop).unwrap_or(rest.len())];
    let text = text.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '*', '_', '\'']);
    if text.len() > scheme.len() {
        text.len()
    } else {
        0
    }
}

/// The web address behind this place in a line. Nothing else is ever opened.
pub fn web_link(line: &str, at: usize) -> Option<String> {
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        let (len, target) = match link(rest) {
            Some(l) if !l.wiki => {
                let url = &rest[l.text.end + 2..l.len - 1];
                (l.len, url.split_whitespace().next().unwrap_or(""))
            }
            _ => (address(rest), &rest[..address(rest)]),
        };
        if len > 0 {
            if (i..i + len).contains(&at) {
                return (address(target) > 0).then(|| target.to_owned());
            }
            i += len;
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is left without the marks, and with a letter for how each part looks.
    fn look(text: &str) -> String {
        let mut out = String::new();
        for line in read(text) {
            for (range, s) in line.parts {
                if s.mark {
                    continue;
                }
                let flags = [
                    (s.bold, 'b'),
                    (s.italic, 'i'),
                    (s.strike, 's'),
                    (s.highlight, 'h'),
                    (s.code, 'c'),
                    (s.link, 'l'),
                    (s.tag, 't'),
                    (s.dim, 'd'),
                    (s.bullet, 'u'),
                ];
                let mut name: String = flags.iter().filter(|f| f.0).map(|f| f.1).collect();
                if s.heading > 0 {
                    name.push_str(&s.heading.to_string());
                }
                match name.is_empty() {
                    true => out.push_str(&text[range]),
                    false => out.push_str(&format!("<{name}:{}>", &text[range])),
                }
            }
            out.push('|');
        }
        out.pop();
        out
    }

    #[test]
    fn words_are_formatted() {
        assert_eq!(look("a **b** *c* ~~d~~ ==e=="), "a <b:b> <i:c> <s:d> <h:e>");
        assert_eq!(look("__b__ and _i_"), "<b:b> and <i:i>");
        assert_eq!(look("***both***"), "<bi:both>");
        assert_eq!(look("**bold *and* more**"), "<b:bold ><bi:and><b: more>");
        assert_eq!(look("*it **and** more*"), "<i:it ><bi:and><i: more>");
        assert_eq!(look("`a **b**` c"), "<c:a **b**> c");
        assert_eq!(look("**ä €**ö"), "<b:ä €>ö");
    }

    #[test]
    fn other_text_is_left_alone() {
        for text in [
            "2 * 3 * 4",
            "snake_case_name",
            "a == b",
            "**open",
            "\\*",
            "",
            "100%",
            "[a] (b)",
            "#1 and C#",
            "a~~",
            "![",
        ] {
            assert_eq!(look(text), text.replace('\\', ""), "{text}");
        }
    }

    #[test]
    fn lines_are_formatted() {
        assert_eq!(look("# Big"), "<1:Big>");
        assert_eq!(look("### a **b**"), "<3:a ><b3:b>");
        assert_eq!(look("#tag #a/b"), "<t:#tag> <t:#a/b>");
        assert_eq!(look("- one"), "<u:- >one");
        assert_eq!(look("12. one"), "<u:12. >one");
        assert_eq!(look("- [ ] open"), "<u:[ ] >open");
        assert_eq!(look("- [x] done"), "<u:[x] ><sd:done>");
        assert_eq!(look("> said"), "<d:> ><i:said>");
        assert_eq!(look("---"), "<d:--->");
    }

    #[test]
    fn code_blocks_end() {
        let text = "```rust\n# no **b**\n```\n# yes";
        assert_eq!(look(text), "<cd:```rust>|<c:# no **b**>|<cd:```>|<1:yes>");
    }

    #[test]
    fn links_open_only_web_pages() {
        assert_eq!(look("[Site](https://a.b/c) x"), "<l:Site> x");
        assert_eq!(look("[[Note]] [[Note|this]]"), "<l:Note> <l:this>");
        assert_eq!(look("see https://a.b/c_d_e."), "see <l:https://a.b/c_d_e>.");
        let line = "a [Site](https://a.b/c) https://d.e, [x](file:///c:/x.exe) [y](calc.exe)";
        assert_eq!(web_link(line, 4).as_deref(), Some("https://a.b/c"));
        assert_eq!(web_link(line, 26).as_deref(), Some("https://d.e"));
        for at in [0, 23, 39, 63, 500] {
            assert_eq!(web_link(line, at), None, "{at}");
        }
    }

    #[test]
    fn boxes_are_found() {
        assert_eq!(task_box("  - [ ] a"), Some(4..7));
        assert_eq!(task_box("> 1. [x] a"), Some(5..8));
        assert_eq!(task_box("- a [ ] "), None);
    }

    #[test]
    fn nothing_is_lost_in_odd_texts() {
        let bits = [
            "*", "_", "`", "[", "]", "(", ")", "=", "~", "#", " ", "\n", "ä", "a", "!", "\\", "> ",
            "- ", "http://", "%", "|", "😀",
        ];
        let mut seed = 7u64;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..12 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                text.push_str(bits[(seed >> 33) as usize % bits.len()]);
            }
            let lines = read(&text);
            let mut at = 0;
            for line in &lines {
                assert_eq!(line.range.start, at, "{text:?}");
                for (range, _) in &line.parts {
                    assert_eq!(range.start, at, "{text:?}");
                    assert!(text.get(range.clone()).is_some(), "{text:?}");
                    at = range.end;
                }
                assert_eq!(line.range.end, at, "{text:?}");
                let own = &text[line.range.clone()];
                task_box(own);
                (0..own.len()).for_each(|i| drop(web_link(own, i)));
                at += 1;
            }
        }
    }
}
