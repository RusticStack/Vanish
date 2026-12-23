//! Picks the line of a dead app-server's stderr that says why it died.

use std::sync::LazyLock;

use regex_lite::Regex;

/// Characters of stderr kept while the process runs.
const TAIL_CHARS: usize = 8192;
/// Characters of the excerpt put into an error message.
const EXCERPT_CHARS: usize = 512;

#[derive(Debug, Default)]
pub(crate) struct StderrTail {
    text: String,
}

impl StderrTail {
    pub(crate) fn push(&mut self, chunk: &str) {
        self.text.push_str(chunk);
        if let Some((cut, _)) = self.text.char_indices().nth_back(TAIL_CHARS)
            && cut > 0
        {
            self.text.drain(..=cut);
        }
    }

    pub(crate) fn excerpt(&self) -> Option<String> {
        excerpt(&self.text)
    }
}

#[expect(clippy::unwrap_used, reason = "the patterns are constants")]
static ERROR_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:[a-z]*error|fatal)(?: ?\[[^\]]+\])?:\s*\S").unwrap());
#[expect(clippy::unwrap_used, reason = "the patterns are constants")]
static EXIT_SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:exit status|exit code|exited with code)\s+\d+\.?$").unwrap()
});

fn strip_vt(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // CSI: parameters end at the first byte in @..~.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // OSC: ends at BEL or ESC \.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn excerpt(raw: &str) -> Option<String> {
    let clean = strip_vt(raw);
    let lines: Vec<String> = clean
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect();
    let last = lines.len().checked_sub(1)?;
    let is_note = |line: &str| {
        line.get(..5)
            .is_some_and(|start| start.eq_ignore_ascii_case("note:"))
            && line.get(5..).is_some_and(|rest| rest.starts_with(' '))
    };
    let ends_with_note = is_note(&lines[last]);
    let cause = if ends_with_note {
        lines.iter().rposition(|line| !is_note(line))
    } else {
        None
    };
    let exit_summary = EXIT_SUMMARY.is_match(&lines[last]);
    let error = lines.iter().rposition(|line| ERROR_LINE.is_match(line));
    let index = match error {
        Some(error) if !exit_summary => error,
        _ => cause.filter(|_| ends_with_note).unwrap_or(last),
    };
    let context = if EXIT_SUMMARY.is_match(&lines[index]) {
        2
    } else {
        usize::from(cause == Some(index) && ends_with_note)
    };
    let picked = &lines[index.saturating_sub(context)..=index];
    let text = picked.join(" | ");
    let length = text.chars().count();
    if length <= EXCERPT_CHARS {
        return Some(text);
    }
    let kept = EXCERPT_CHARS - 1;
    Some(if picked.len() > 1 {
        let tail: String = text.chars().skip(length - kept).collect();
        format!("…{tail}")
    } else {
        let head: String = text.chars().take(kept).collect();
        format!("{head}…")
    })
}
