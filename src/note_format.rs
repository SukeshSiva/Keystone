//! What the right-click menu of a note does to its Markdown. The same for the desktop and
//! the panel.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Strike,
    Highlight,
    Heading,
    Subheading,
    Normal,
    Bullets,
    Numbers,
    Tasks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Cut,
    Copy,
    Paste,
    Format(Format),
}

pub struct Item {
    pub choice: Choice,
    /// One character of the icon font, or up to two letters.
    pub icon: &'static str,
    pub label: &'static str,
    pub keys: &'static str,
}

const fn item(choice: Choice, icon: &'static str, label: &'static str, keys: &'static str) -> Item {
    Item {
        choice,
        icon,
        label,
        keys,
    }
}

/// The menu, with a line between the groups.
pub const MENU: [&[Item]; 4] = [
    &[
        item(Choice::Cut, "\u{E8C6}", "Cut", "Ctrl+X"),
        item(Choice::Copy, "\u{E8C8}", "Copy", "Ctrl+C"),
        item(Choice::Paste, "\u{E77F}", "Paste", "Ctrl+V"),
    ],
    &[
        item(Choice::Format(Format::Heading), "H1", "Heading", ""),
        item(Choice::Format(Format::Subheading), "H2", "Subheading", ""),
        item(Choice::Format(Format::Normal), "T", "Normal text", ""),
    ],
    &[
        item(
            Choice::Format(Format::Bullets),
            "\u{E8FD}",
            "Bullet list",
            "",
        ),
        item(Choice::Format(Format::Numbers), "1.", "Numbered list", ""),
        item(Choice::Format(Format::Tasks), "\u{E73A}", "Checklist", ""),
    ],
    &[
        item(Choice::Format(Format::Bold), "\u{E8DD}", "Bold", "Ctrl+B"),
        item(
            Choice::Format(Format::Italic),
            "\u{E8DB}",
            "Italic",
            "Ctrl+I",
        ),
        item(
            Choice::Format(Format::Strike),
            "\u{EDE0}",
            "Strikethrough",
            "",
        ),
        item(
            Choice::Format(Format::Highlight),
            "\u{E7E6}",
            "Highlight",
            "",
        ),
    ],
];

/// Replaces `range` with `text`, and then selects `select`. All in bytes.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub select: Range<usize>,
}

/// Formats the selection, or takes the format away if all of it has it already.
pub fn apply(text: &str, selection: Range<usize>, format: Format) -> Edit {
    match format {
        Format::Bold => inline(text, selection, "**"),
        Format::Italic => inline(text, selection, "*"),
        Format::Strike => inline(text, selection, "~~"),
        Format::Highlight => inline(text, selection, "=="),
        _ => block(text, selection, format),
    }
}

/// The lines that are touched, without their line breaks.
fn lines(text: &str, selection: &Range<usize>) -> Vec<Range<usize>> {
    let start = text[..selection.start].rfind('\n').map_or(0, |i| i + 1);
    let mut end = selection.end;
    // A selection that stops at the start of a line doesn't mean that line.
    if end > selection.start && text[..end].ends_with('\n') {
        end -= 1;
    }
    let end = text[end..].find('\n').map_or(text.len(), |i| end + i);
    let mut at = start;
    let ranges = text[start..end].split('\n').map(|line| {
        let range = at..at + line.len();
        at = range.end + 1;
        range
    });
    ranges.collect()
}

/// The length of the spaces, and of the heading or list mark after them.
fn marker(line: &str) -> (usize, usize) {
    let body = line.trim_start();
    let indent = line.len() - body.len();
    let hashes = body.len() - body.trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && body[hashes..].starts_with(' ') {
        return (indent, hashes + 1);
    }
    for mark in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ "] {
        if body.starts_with(mark) {
            return (indent, mark.len());
        }
    }
    let digits = body.len() - body.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    match (1..=9).contains(&digits) && body[digits..].starts_with(". ") {
        true => (indent, digits + 2),
        false => (indent, 0),
    }
}

fn block(text: &str, selection: Range<usize>, format: Format) -> Edit {
    let lines = lines(text, &selection);
    let skip = |line: &str| lines.len() > 1 && line.trim().is_empty();
    let has = |line: &str| {
        let (indent, len) = marker(line);
        let mark = &line[indent..indent + len];
        match format {
            Format::Heading => mark == "# ",
            Format::Subheading => mark == "## ",
            Format::Bullets => ["- ", "* ", "+ "].contains(&mark),
            Format::Numbers => mark.ends_with(". "),
            Format::Tasks => mark.contains('['),
            _ => false,
        }
    };
    let mut asked = lines.iter().map(|l| &text[l.clone()]).filter(|l| !skip(l));
    let remove = asked.all(has);
    let mut number = 0;
    let mut out = Vec::new();
    for range in &lines {
        let line = &text[range.clone()];
        if skip(line) {
            out.push(line.to_owned());
            continue;
        }
        number += 1;
        let (indent, len) = marker(line);
        let (space, body) = (&line[..indent], &line[indent + len..]);
        out.push(match format {
            _ if remove => format!("{space}{body}"),
            Format::Heading => format!("# {body}"),
            Format::Subheading => format!("## {body}"),
            Format::Bullets => format!("{space}- {body}"),
            Format::Numbers => format!("{space}{number}. {body}"),
            Format::Tasks => format!("{space}- [ ] {body}"),
            _ => format!("{space}{body}"),
        });
    }
    let range = lines[0].start..lines[lines.len() - 1].end;
    let new = out.join("\n");
    let end = range.start + new.len();
    let select = if selection.is_empty() {
        // The caret stays in its word.
        let (indent, len) = marker(&text[range.clone()]);
        let body = range.len() - indent - len;
        let caret = end - (range.end - selection.start).min(body);
        caret..caret
    } else {
        range.start..end
    };
    Edit {
        range,
        text: new,
        select,
    }
}

/// The word around the caret, if it is inside of one.
fn word(text: &str, caret: usize) -> Range<usize> {
    let part = |c: &char| c.is_alphanumeric();
    let before: usize = text[..caret]
        .chars()
        .rev()
        .take_while(part)
        .map(char::len_utf8)
        .sum();
    let after: usize = text[caret..]
        .chars()
        .take_while(part)
        .map(char::len_utf8)
        .sum();
    match before > 0 && after > 0 {
        true => caret - before..caret + after,
        false => caret..caret,
    }
}

/// Leaves out the marks at one end of a selection whose others are outside of it.
fn balanced(bytes: &[u8], part: Range<usize>, sign: u8) -> Range<usize> {
    let run = |bytes: &mut dyn Iterator<Item = &u8>| bytes.take_while(|b| **b == sign).count();
    let (before, after) = (
        run(&mut bytes[..part.start].iter().rev()),
        run(&mut bytes[part.end..].iter()),
    );
    let own = &bytes[part.clone()];
    let (first, last) = (run(&mut own.iter()), run(&mut own.iter().rev()));
    if first == own.len() {
        part
    } else if first == 0 && after == 0 {
        part.start..part.end - last.min(before)
    } else if last == 0 && before == 0 {
        part.start + first.min(after)..part.end
    } else {
        part
    }
}

fn inline(text: &str, selection: Range<usize>, mark: &str) -> Edit {
    let len = mark.len();
    let sign = mark.as_bytes()[0];
    let run = |bytes: &mut dyn Iterator<Item = &u8>| bytes.take_while(|b| **b == sign).count();
    // Three stars are bold and italic, so either can go.
    let is_on = |count: usize| count == len || count >= 3;
    let bytes = text.as_bytes();
    let outside = |r: &Range<usize>| {
        let before = run(&mut bytes[..r.start].iter().rev());
        is_on(before.min(run(&mut bytes[r.end..].iter())))
    };
    let inside = |r: &Range<usize>| {
        let part = &bytes[r.clone()];
        let both = run(&mut part.iter()).min(run(&mut part.iter().rev()));
        part.len() > both * 2 && is_on(both)
    };

    let selection = match selection.is_empty() {
        true => word(text, selection.start),
        false => selection,
    };
    if selection.is_empty() {
        // The caret goes between the marks.
        let at = selection.start;
        return match outside(&selection) {
            true => Edit {
                range: at - len..at + len,
                text: String::new(),
                select: at - len..at - len,
            },
            false => Edit {
                range: at..at,
                text: mark.repeat(2),
                select: at + len..at + len,
            },
        };
    }

    // Marks only work within a line, and after what makes it a list.
    let mut parts = Vec::new();
    for line in lines(text, &selection) {
        let (indent, mark) = marker(&text[line.clone()]);
        let from = selection.start.max(line.start + indent + mark);
        let to = selection.end.min(line.end);
        if from < to {
            let part = &text[from..to];
            let start = from + part.len() - part.trim_start().len();
            let end = start + part.trim().len();
            parts.push(balanced(bytes, start..end, sign));
        }
    }
    parts.retain(|p| !p.is_empty());
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return Edit {
            range: selection.clone(),
            text: text[selection.clone()].to_owned(),
            select: selection,
        };
    };
    let (first, last) = (first.start, last.end);

    let remove = parts.iter().all(|p| outside(p) || inside(p));
    // Where, how much goes, and what comes.
    let mut edits: Vec<(usize, usize, &str)> = Vec::new();
    for p in &parts {
        if !remove {
            if !outside(p) && !inside(p) {
                edits.extend([(p.start, 0, mark), (p.end, 0, mark)]);
            }
        } else if outside(p) {
            edits.extend([(p.start - len, len, ""), (p.end, len, "")]);
        } else {
            edits.extend([(p.start, len, ""), (p.end - len, len, "")]);
        }
    }
    let start = edits[0].0;
    let end = edits.last().map_or(start, |e| e.0 + e.1);
    let (mut new, mut at) = (String::new(), start);
    // How far the start and the end of the selection move.
    let (mut from, mut to) = (first as isize, last as isize);
    for (place, gone, come) in edits {
        new += &text[at..place];
        new += come;
        at = place + gone;
        let moved = come.len() as isize - gone as isize;
        if place < first || (place == first && gone == 0) {
            from += moved;
        }
        if place < last {
            to += moved;
        }
    }
    new += &text[at..end];
    Edit {
        range: start..end,
        text: new,
        select: from as usize..to as usize,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `[` and `]` are the selection, and `|` is a caret.
    fn run(shown: &str, format: Format) -> String {
        let from = shown.find(['[', '|']).unwrap();
        let mut text = shown.to_owned();
        let caret = text.remove(from) == '|';
        let to = match caret {
            true => from,
            false => text.rfind(']').unwrap(),
        };
        if !caret {
            text.remove(to);
        }
        let e = apply(&text, from..to, format);
        text.replace_range(e.range, &e.text);
        match e.select.is_empty() {
            true => text.insert(e.select.start, '|'),
            false => {
                text.insert(e.select.end, ']');
                text.insert(e.select.start, '[');
            }
        }
        text
    }

    #[test]
    fn marks_go_around_and_away() {
        use Format::*;
        for (before, format, after) in [
            ("a [b] c", Bold, "a **[b]** c"),
            ("a **[b]** c", Bold, "a [b] c"),
            ("a [**b**] c", Bold, "a [b] c"),
            ("**[b]**", Italic, "***[b]***"),
            ("***[b]***", Bold, "*[b]*"),
            ("***[b]***", Italic, "**[b]**"),
            ("|", Italic, "*|*"),
            ("*|*", Italic, "|"),
            ("one tw|o", Highlight, "one ==[two]=="),
            ("one two|", Bold, "one two**|**"),
            ("[ a ]", Strike, " ~~[a]~~ "),
            ("[ ]", Bold, "[ ]"),
            ("[ä 😀]", Bold, "**[ä 😀]**"),
        ] {
            assert_eq!(run(before, format), after, "{before} {format:?}");
        }
        // Each line on its own, after its bullet. The brackets of tasks would confuse `run`.
        assert_eq!(run("[- a\n\n2. b]", Bold), "- **[a**\n\n2. **b]**");
        assert_eq!(run("- **[a**\n\n2. **b]**", Bold), "- [a\n\n2. b]");
    }

    #[test]
    fn lines_become_headings_and_lists() {
        use Format::*;
        for (before, format, after) in [
            ("a\nb|c\nd", Heading, "a\n# b|c\nd"),
            ("# b|c", Subheading, "## b|c"),
            ("## b|c", Subheading, "b|c"),
            ("- b|c", Heading, "# b|c"),
            ("#| bc", Normal, "|bc"),
            ("  1. b|c", Normal, "  b|c"),
            ("|", Bullets, "- |"),
            ("[a\n\n# b\n- c]", Bullets, "[- a\n\n- b\n- c]"),
            ("[- a\n* b]", Bullets, "[a\nb]"),
            ("[- a\n  - b\nc\n]", Numbers, "[1. a\n  2. b\n3. c]\n"),
            ("#tag|", Heading, "# #tag|"),
        ] {
            assert_eq!(run(before, format), after, "{before} {format:?}");
        }
        assert_eq!(apply("a\nb", 0..3, Tasks).text, "- [ ] a\n- [ ] b");
        assert_eq!(apply("- [x] a\n- [ ] b", 0..15, Tasks).text, "a\nb");
        assert_eq!(apply("- [x] a", 0..7, Bullets).text, "- a");
    }

    /// Any selection in any text has to give a text that makes sense.
    #[test]
    fn nothing_breaks_it() {
        let mut seed = 7u64;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let pieces = [
            "a", "*", "**", "~~", "==", " ", "\n", "- ", "- [ ] ", "# ", "1. ", "ä", "😀",
        ];
        let formats: Vec<Format> = MENU
            .iter()
            .flat_map(|g| g.iter())
            .filter_map(|i| match i.choice {
                Choice::Format(f) => Some(f),
                _ => None,
            })
            .collect();
        assert_eq!(formats.len(), 10);
        let letters = |t: &str| {
            t.chars()
                .filter(|c| "aä😀".contains(*c))
                .collect::<String>()
        };
        for _ in 0..30_000 {
            let text: String = (0..next(12)).map(|_| pieces[next(pieces.len())]).collect();
            let places: Vec<usize> = (0..=text.len())
                .filter(|i| text.is_char_boundary(*i))
                .collect();
            let (a, b) = (places[next(places.len())], places[next(places.len())]);
            let format = formats[next(formats.len())];
            let e = apply(&text, a.min(b)..a.max(b), format);
            let mut new = text.clone();
            new.replace_range(e.range, &e.text);
            assert_eq!(letters(&text), letters(&new), "{text:?} {format:?}");
            assert!(
                new.get(e.select.clone()).is_some(),
                "{text:?} {a} {b} {format:?}"
            );
        }
    }
}
