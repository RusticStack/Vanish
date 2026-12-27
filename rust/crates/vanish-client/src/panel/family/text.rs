//! What the rows write: titles and one-line previews, without the marks of Markdown.

use std::borrow::Cow;
use std::sync::LazyLock;

use fancy_regex::{Captures, Regex, Replacer};
use unicode_segmentation::UnicodeSegmentation;
use vanish_contracts::OrchestrationV2TurnItemStatus as Status;

use super::progress::is_settled;
use crate::chat::Subagent;
use crate::composer::token_text;

/// UTF-16 units of a preview, as the server counts text.
const PREVIEW_UNITS: usize = 280;
/// A title made from a prompt longer than the first is cut to the second.
const TITLE_UNITS: usize = 80;
const CUT_TITLE_UNITS: usize = 77;
/// A preview reads this much of a long text first. Only marks can make that too little.
const PREVIEW_BYTES: usize = 4096;

type Pattern = LazyLock<Option<Regex>>;

macro_rules! pattern {
    ($name:ident, $pattern:literal) => {
        static $name: Pattern = LazyLock::new(|| Regex::new($pattern).ok());
    };
}

// Brackets that are no link match whole and stay: trying again from each of them is quadratic.
pattern!(
    LINK,
    r"!?\[([^\]]+)(?:\z|\](\((?:\\.|[^\\()]|\((?:\\.|[^\\()])*\))*\))?)"
);
pattern!(
    LINK_IN_PREVIEW,
    r"\[([^\]]+)(?:\z|\](?:(\([^)\s]*(?:\)|\z))|\((?:[^)\s]*\]\()?)?)"
);
pattern!(BULLET, r"(?m)^[ \t]*[-*][ \t]+");
pattern!(HEADING, r"(?m)^[ \t]{0,3}#{1,6}[ \t]+(?=\S)");
pattern!(CODE, "`[^`\n]+`");
// The marks must touch a word, which leaves globs, products and snake_case alone.
pattern!(
    STRONG,
    r"(?<![0-9A-Za-z_*\\/])(\*{2,3})(?=[^\s*/])([^\n]+?)(?<=[^\s*/])\1(?![0-9A-Za-z_*/])"
);
pattern!(
    EMPHASIS,
    r#"(?<![0-9A-Za-z_*\\/])([*_])(?=[\p{L}\p{N}"'(])([^*_\n]+?)(?<=[^\s*_/])\1(?![0-9A-Za-z_*/])"#
);
pattern!(
    REPORTED_MODEL,
    r"(?i)^Requested model [^;\n]+;\s*the provider reported running [^\n]+?\.(?=\s|\z)\s*"
);

fn replaced<'t>(pattern: &Pattern, text: &'t str, with: impl Replacer) -> Cow<'t, str> {
    pattern
        .as_ref()
        .and_then(|pattern| pattern.try_replacen(text, 0, with).ok())
        .unwrap_or(Cow::Borrowed(text))
}

/// A link becomes its label.
fn label(found: &Captures<'_, str>) -> String {
    let group = if found.get(2).is_some() { 1 } else { 0 };
    found
        .get(group)
        .map_or_else(String::new, |found| found.as_str().to_owned())
}

/// The text that Markdown stands for, with its lines.
fn plain(markdown: &str) -> Cow<'_, str> {
    if !markdown.contains(['[', '#', '*', '`', '_', '-']) {
        return Cow::Borrowed(markdown);
    }
    let text = replaced(&LINK, markdown, label);
    let text = replaced(&BULLET, &text, "").into_owned();
    let text = replaced(&HEADING, &text, "");
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    let code = CODE.as_ref().map(|code| code.find_iter(&*text));
    for span in code.into_iter().flatten().map_while(Result::ok) {
        out.push_str(&without_emphasis(&text[from..span.start()]));
        out.push_str(span.as_str().trim_matches('`'));
        from = span.end();
    }
    out.push_str(&without_emphasis(&text[from..]));
    Cow::Owned(out)
}

fn without_emphasis(text: &str) -> String {
    let text = text.replace('`', "");
    if !text.contains(['*', '_']) {
        return text;
    }
    let text = replaced(&STRONG, &text, "$2");
    replaced(&EMPHASIS, &text, "$2").into_owned()
}

/// What an agent used so far, a workflow with all its members.
pub(super) fn used(agent: &Subagent) -> Option<String> {
    let workflow = agent.workflow.as_ref();
    let tools = workflow.and_then(|workflow| workflow.tool_calls);
    let tokens = workflow.and_then(|workflow| workflow.total_tokens);
    usage(tools.or(agent.tool_calls), tokens.or(agent.total_tokens))
}

pub(super) fn usage(tools: Option<u64>, tokens: Option<u64>) -> Option<String> {
    let tools = tools.filter(|tools| *tools > 0).map(|tools| {
        let word = if tools == 1 { "tool" } else { "tools" };
        format!("{tools} {word}")
    });
    let tokens = tokens.filter(|tokens| *tokens > 0);
    let tokens = tokens.map(|tokens| format!("{} tokens", token_text(tokens)));
    let parts: Vec<String> = tools.into_iter().chain(tokens).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The last place up to `end` that does not split a visible character.
fn boundary(text: &str, end: usize) -> usize {
    text.grapheme_indices(true)
        .map(|(at, _)| at)
        .chain([text.len()])
        .take_while(|at| *at <= end)
        .last()
        .unwrap_or(0)
}

struct Line {
    text: String,
    cut: bool,
}

impl Line {
    fn cut(text: &str) -> Self {
        Self {
            text: format!("{}…", text.trim_end()),
            cut: true,
        }
    }

    fn shown(self) -> Option<String> {
        (!self.text.is_empty()).then_some(self.text)
    }
}

/// The start of a text on one line.
fn one_line(text: &str) -> Line {
    let mut line = String::new();
    let mut units = 0;
    for word in text.split_whitespace() {
        if !line.is_empty() {
            if units == PREVIEW_UNITS {
                return Line::cut(&line);
            }
            line.push(' ');
            units += 1;
        }
        for mark in word.chars() {
            let end = line.len();
            line.push(mark);
            units += mark.len_utf16();
            if units > PREVIEW_UNITS {
                return Line::cut(&line[..boundary(&line, end)]);
            }
        }
    }
    Line {
        text: line,
        cut: false,
    }
}

/// What to show of an agent first: its result once it is done, before that what it does.
fn in_order<'a>(
    status: Status,
    result: Option<&'a str>,
    doing: Option<&'a str>,
) -> impl Iterator<Item = &'a str> {
    let texts = if is_settled(status) {
        [result, doing]
    } else {
        [doing, result]
    };
    texts.into_iter().flatten()
}

/// The start of an agent's work or result on one line, as it was written.
pub(super) fn detail_preview(
    status: Status,
    result: Option<&str>,
    doing: Option<&str>,
) -> Option<String> {
    in_order(status, result, doing).find_map(|text| one_line(text).shown())
}

/// The start of an agent's work or result on one line, without marks.
pub(super) fn card_preview(
    status: Status,
    result: Option<&str>,
    doing: Option<&str>,
) -> Option<String> {
    let preview = |text: &str| {
        let start = &text[..text.floor_char_boundary(PREVIEW_BYTES)];
        let line = one_line(&plain(start));
        if line.cut || start.len() == text.len() {
            line.shown()
        } else {
            one_line(&plain(text)).shown()
        }
    };
    in_order(status, result, doing)
        .find_map(preview)
        .filter(|preview| !is_end_notice(preview))
}

/// The server's note that a task ended, which says nothing the status does not.
fn is_end_notice(text: &str) -> bool {
    const NOTICE: &str = "Child task ended with status";
    text.get(..NOTICE.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(NOTICE))
        && !text[NOTICE.len()..]
            .starts_with(|next: char| next.is_ascii_alphanumeric() || next == '_')
}

/// A text without marks on one line.
pub(super) fn card_detail(text: &str) -> Option<String> {
    if is_end_notice(text) {
        return None;
    }
    let text = plain(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// A preview for a narrow row, where a link that was cut off is still only its label.
pub(super) fn compact(raw: &str) -> Option<String> {
    let text = replaced(&REPORTED_MODEL, raw, "");
    let mut text = replaced(&LINK_IN_PREVIEW, &text, label).into_owned();
    text.retain(|mark| !matches!(mark, '*' | '`' | '#'));
    let text = text.trim();
    card_detail(if text.is_empty() { raw } else { text })
}

/// The start of a prompt, for an agent without a title.
pub(super) fn prompt_title(prompt: &str) -> Cow<'_, str> {
    let mut units = 0;
    let mut end = 0;
    for (at, mark) in prompt.char_indices() {
        units += mark.len_utf16();
        if units <= CUT_TITLE_UNITS {
            end = at + mark.len_utf8();
        }
        if units > TITLE_UNITS {
            let start = &prompt[..at + mark.len_utf8()];
            return Cow::Owned(format!("{}...", &start[..boundary(start, end)]));
        }
    }
    Cow::Borrowed(prompt)
}

/// The title of an agent as a reader wants it: `/root/fix_login` is Fix Login.
pub(super) fn agent_title(title: &str) -> String {
    const PREFIX: &str = "Subagent:";
    let title = match title.get(..PREFIX.len()) {
        Some(start) if start.eq_ignore_ascii_case(PREFIX) => title[PREFIX.len()..].trim_start(),
        _ => title,
    };
    let path = title
        .strip_prefix("/root/")
        .map(|path| path.strip_suffix('/').unwrap_or(path))
        .filter(|path| path.split('/').all(|part| !part.is_empty()));
    let Some(name) = path.and_then(|path| path.rsplit('/').next()) else {
        return title.to_owned();
    };
    let words: Vec<String> = name
        .split(|mark: char| mark == '_' || mark.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut letters = word.chars();
            let first = letters.next().into_iter().flat_map(char::to_uppercase);
            first.chain(letters).collect()
        })
        .collect();
    if words.is_empty() {
        title.to_owned()
    } else {
        words.join(" ")
    }
}
