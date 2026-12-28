//! What comments, quotes and the rendered view need from the text of a file. Lines count from 0.

use std::sync::LazyLock;

use regex::Regex;

/// Lines `first` to `last` without the last line break.
#[must_use]
pub fn lines(text: &str, first: usize, last: usize) -> &str {
    let start = start_of(text, first);
    let rest = &text[start..];
    let count = last.saturating_sub(first) + 1;
    let end = rest
        .match_indices('\n')
        .nth(count - 1)
        .map_or(rest.len(), |(at, _)| at);
    &rest[..end]
}

/// How many lines an editor shows; the empty one after the last line break does not count.
#[must_use]
pub fn count(text: &str) -> usize {
    text.matches('\n').count() + usize::from(!text.ends_with('\n'))
}

/// The editor supplies the full buffer, even for one key. Compare unchanged blocks
/// from both ends and recount only the middle. An LF byte cannot split a UTF-8 character.
pub(super) fn edited_breaks(before: &str, after: &str, breaks: usize) -> usize {
    const BLOCK: usize = 1024;
    let a = before.as_bytes();
    let b = after.as_bytes();
    let head = a
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(b.as_chunks::<BLOCK>().0)
        .take_while(|(a, b)| a == b)
        .count()
        * BLOCK;
    let (a, b) = (&a[head..], &b[head..]);
    let tail = a
        .rchunks_exact(BLOCK)
        .zip(b.rchunks_exact(BLOCK))
        .take_while(|(a, b)| a == b)
        .count()
        * BLOCK;
    let (removed, added) = (&a[..a.len() - tail], &b[..b.len() - tail]);
    if removed.len() + added.len() >= after.len() {
        return after.matches('\n').count();
    }
    let in_bytes = |part: &[u8]| part.iter().filter(|&&byte| byte == b'\n').count();
    breaks - in_bytes(removed) + in_bytes(added)
}

fn start_of(text: &str, line: usize) -> usize {
    let Some(before) = line.checked_sub(1) else {
        return 0;
    };
    text.match_indices('\n')
        .nth(before)
        .map_or(text.len(), |(at, _)| at + 1)
}

/// Where quoted lines are now: the same lines nearest to where they were. When they were
/// changed they stay where they were, as long as the file is that long.
#[must_use]
pub fn relocate(text: &str, quoted: &str, first: usize, last: usize) -> Option<(usize, usize)> {
    let now: Vec<&str> = text.split('\n').collect();
    let wanted: Vec<&str> = quoted.split('\n').collect();
    let same = |at: usize| now.get(at..at + wanted.len()) == Some(&wanted[..]);
    let nearest = (0..now.len()).find_map(|away| {
        let above = first.checked_sub(away).filter(|at| same(*at));
        above.or_else(|| Some(first + away).filter(|at| same(*at)))
    });
    match nearest {
        Some(at) => Some((at, at + wanted.len() - 1)),
        None if first < now.len() => Some((first, last.min(now.len() - 1))),
        None => None,
    }
}

/// The length of the settings between `---` lines at the start of a Markdown file.
fn front_matter(text: &str) -> usize {
    let mut at = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        at += line.len();
        let marks = line.trim_end() == "---";
        if index == 0 && !(marks && line.ends_with('\n')) {
            return 0;
        }
        if index > 0 && marks {
            return at;
        }
    }
    0
}

/// Markdown without its front matter.
#[must_use]
pub fn without_front_matter(text: &str) -> &str {
    &text[front_matter(text)..]
}

static TASK: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(?:[ \t]|>)*(?:[-*+]|\d+[.)])[ \t]+\[([ xX])\][ \t]").ok());

/// Ticks the box of one task, counted from 0 over the document. `None` when it has no such task.
#[must_use]
pub fn toggle_task(text: &str, index: usize, checked: bool) -> Option<String> {
    let task = TASK.as_ref()?;
    let mut at = front_matter(text);
    let mut fence: Option<&str> = None;
    let mut seen = 0;
    for line in text[at..].split_inclusive('\n') {
        let start = line.trim_start();
        let mark = ["```", "~~~"]
            .into_iter()
            .find(|mark| start.starts_with(mark));
        match (fence, mark) {
            (None, Some(mark)) => fence = Some(mark),
            (Some(open), Some(mark)) if open == mark => fence = None,
            _ => {}
        }
        let found = task.captures(line).and_then(|found| found.get(1));
        if let Some(found) = found.filter(|_| fence.is_none() && mark.is_none()) {
            if seen == index {
                let mut next = text.to_owned();
                let mark = if checked { "x" } else { " " };
                next.replace_range(at + found.start()..at + found.end(), mark);
                return Some(next);
            }
            seen += 1;
        }
        at += line.len();
    }
    None
}

/// The word after the fence when lines of this file are quoted in Markdown.
#[must_use]
pub fn language(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((_, ending)) if !ending.is_empty() => ending.to_lowercase(),
        _ => "text".to_owned(),
    }
}

/// The text of a file from its bytes: UTF-8, or UTF-16 with a byte order mark. `None` for
/// anything else.
#[must_use]
pub fn decode(bytes: Vec<u8>) -> Option<String> {
    let wide = |bytes: &[u8], join: fn([u8; 2]) -> u16| {
        let units = bytes.as_chunks().0.iter().map(|pair| join(*pair));
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .ok()
    };
    match bytes.as_slice() {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => std::str::from_utf8(rest).ok().map(str::to_owned),
        _ => String::from_utf8(bytes).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_follows_its_lines() {
        let text = "a\nb\nc\nb\nc\nd\n";
        assert_eq!(lines(text, 1, 2), "b\nc");
        assert_eq!(lines(text, 5, 9), "d\n");
        assert_eq!(relocate(text, "b\nc", 1, 2), Some((1, 2)));
        assert_eq!(relocate(text, "b\nc", 4, 5), Some((3, 4)));
        assert_eq!(relocate(text, "gone", 2, 3), Some((2, 3)));
        assert_eq!(relocate("a", "gone", 7, 8), None);
        assert_eq!((count(text), count("a\nb"), count("")), (6, 2, 1));
    }

    #[test]
    fn only_the_wanted_task_changes() {
        let text =
            "---\nlist: x\n---\n- [ ] one\n```\n- [ ] code\n```\n1. [x] two\r\n> - [ ] three\n";
        assert!(without_front_matter(text).starts_with("- [ ] one"));
        assert_eq!(without_front_matter("--- a\n---\n"), "--- a\n---\n");
        let next = toggle_task(text, 1, false).unwrap();
        assert_eq!(next, text.replace("[x] two", "[ ] two"));
        let next = toggle_task(text, 2, true).unwrap();
        assert_eq!(next, text.replace("[ ] three", "[x] three"));
        assert_eq!(toggle_task(text, 3, true), None);
    }

    #[test]
    fn bytes_become_text_only_when_they_are_text() {
        assert_eq!(decode(b"\xff\xfea\0b\0".to_vec()).as_deref(), Some("ab"));
        assert_eq!(decode("\u{feff}ä".into()).as_deref(), Some("ä"));
        assert_eq!(decode(vec![0xb0, 0xa1]), None);
    }
}
