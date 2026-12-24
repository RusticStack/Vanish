//! File links and context links of a message, marked so that the app can draw them as chips.
//!
//! The text view knows links, not what they lead to. A chip is written into the text as
//! `START kind SEPARATOR label SEPARATOR target SEPARATOR source END`, characters no message holds.
//! Every ASCII character in it that Markdown could read as its own stands `HIDDEN` higher.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;

use vanish_client::chat::{Chip, Mentions};
use vanish_client::pull_requests::PullRequestPlace;

use super::links::{self, ChatFileLink, file_link, has_drive};
use super::quotes::QUOTE;
use super::rows::shared;

const START: char = '\u{E000}';
const SEPARATOR: char = '\u{E001}';
const END: char = '\u{E002}';
const HIDDEN: u32 = 0xE100;

/// Context the user attached to a message.
const CONTEXT: &str = "vanish-context://v1/";

/// Files a name alone stands for, though it has no ending.
const NAMES: [&str; 6] = [
    "Makefile",
    "Dockerfile",
    "README",
    "LICENSE",
    "CHANGELOG",
    "Justfile",
];

/// A stretch of the text that becomes a chip.
struct Found<'a> {
    from: usize,
    to: usize,
    kind: &'a str,
    /// What it was called; none for a path that names itself.
    label: Option<&'a str>,
    target: Cow<'a, str>,
    file: Option<ChatFileLink>,
}

/// The text with its chips marked; none when it has no chip.
pub fn marked(text: &str, names: &Mentions) -> Option<String> {
    let may =
        text.contains(['`', '/', '\\', '$']) || text.contains("](") || text.contains(FOLLOW_UP);
    if !may || text.contains(START) {
        return None;
    }
    let found = find(text, names);
    if found.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(2 * text.len());
    let mut at = 0;
    for (chip, label) in found.iter().zip(labels(&found)) {
        out.push_str(&text[at..chip.from]);
        at = chip.to;
        if chip.kind == WORDS {
            out.push_str(&label);
            continue;
        }
        out.push(START);
        for (at, part) in [chip.kind, &label, &chip.target, &text[chip.from..chip.to]]
            .into_iter()
            .enumerate()
        {
            if at > 0 {
                out.push(SEPARATOR);
            }
            out.extend(part.chars().map(hidden));
        }
        out.push(END);
    }
    out.push_str(&text[at..]);
    Some(out)
}

/// The text as it is read, and where the source of each chip stands in it.
pub fn with_chips(text: &str, names: &Mentions) -> (String, Vec<Chip>) {
    let found = find(text, names);
    let mut out = String::with_capacity(text.len());
    let mut chips = Vec::new();
    let mut at = 0;
    for (chip, label) in found.iter().zip(labels(&found)) {
        out.push_str(&text[at..chip.from]);
        at = chip.to;
        if chip.kind == WORDS {
            out.push_str(&label);
            continue;
        }
        let from = out.len();
        out.push_str(&text[chip.from..chip.to]);
        chips.push(Chip {
            source: from..out.len(),
            label,
        });
    }
    out.push_str(&text[at..]);
    (out, chips)
}

fn labels(found: &[Found]) -> Vec<String> {
    let mut paths: HashMap<&str, Vec<&str>> = HashMap::new();
    for file in found.iter().filter_map(|chip| chip.file.as_ref()) {
        let same = paths.entry(name(&file.path)).or_default();
        if !same.contains(&&*file.path) {
            same.push(&file.path);
        }
    }
    let label = |chip: &Found| match &chip.file {
        Some(file) => {
            let same = paths.get(name(&file.path));
            called(file, same.is_some_and(|same| same.len() > 1))
        }
        None if chip.kind == WORDS => chip.label.unwrap_or_default().to_owned(),
        None => unescaped(chip.label.unwrap_or_default()),
    };
    found.iter().map(label).collect()
}

fn hidden(c: char) -> char {
    if c.is_ascii_punctuation() || c == ' ' {
        char::from_u32(HIDDEN + u32::from(c)).unwrap_or(c)
    } else {
        c
    }
}

fn name(path: &str) -> &str {
    let path = path.trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// `row.rs`, `row.rs · src/chat` when the message has another file of that name, `row.rs · L12–20`.
fn called(file: &ChatFileLink, ambiguous: bool) -> String {
    let name = name(&file.path);
    let mut label = name.to_owned();
    if ambiguous {
        let before = file.path.trim_end_matches(['/', '\\']);
        let before = before[..before.len() - name.len()].trim_end_matches(['/', '\\']);
        let mut folders: Vec<&str> = before.rsplit(['/', '\\']).take(2).collect();
        folders.reverse();
        if !before.is_empty() {
            let _ = write!(label, " · {}", folders.join("/"));
        }
    }
    if let Some(line) = file.line {
        let _ = write!(label, " · L{line}");
        if let Some(end) = file.end_line.filter(|end| *end != line) {
            let _ = write!(label, "–{end}");
        } else if let Some(column) = file.column {
            let _ = write!(label, ":C{column}");
        }
    }
    label
}

/// Reads a text line by line and knows which lines are code between fences.
#[derive(Default)]
pub(super) struct Fences {
    /// The character of the open fence and how many of them.
    open: Option<(u8, usize)>,
}

impl Fences {
    /// Whether the next line is prose: neither a fence nor code between two.
    pub(super) fn prose(&mut self, line: &str) -> bool {
        let bare = line.trim_start_matches([' ', '>']);
        let mark = bare
            .bytes()
            .next()
            .filter(|mark| matches!(mark, b'`' | b'~'));
        let run = mark.map_or(0, |mark| {
            bare.bytes().take_while(|byte| *byte == mark).count()
        });
        match (self.open, mark) {
            (Some((open, count)), Some(mark)) => {
                if mark == open && run >= count && bare[run..].trim().is_empty() {
                    self.open = None;
                }
                false
            }
            (Some(_), None) => false,
            (None, Some(mark)) if run >= 3 && !(mark == b'`' && bare[run..].contains('`')) => {
                self.open = Some((mark, run));
                false
            }
            (None, _) => true,
        }
    }
}

fn find<'a>(text: &'a str, names: &'a Mentions) -> Vec<Found<'a>> {
    let mut found = Vec::new();
    let mut fences = Fences::default();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let from = start;
        start += line.len();
        if fences.prose(line) {
            in_line(text, from, from + line.trim_end().len(), names, &mut found);
        }
    }
    found
}

fn in_line<'a>(
    text: &'a str,
    from: usize,
    to: usize,
    names: &'a Mentions,
    found: &mut Vec<Found<'a>>,
) {
    let bytes = text.as_bytes();
    let mut at = from;
    while at < to {
        match bytes[at] {
            b'\\' => at += 2,
            b'`' => {
                let run = bytes[at..to]
                    .iter()
                    .take_while(|byte| **byte == b'`')
                    .count();
                let inner = at + run;
                let Some(length) = text[inner..to].find(&"`".repeat(run)) else {
                    at = inner;
                    continue;
                };
                let code = &text[inner..inner + length];
                let end = inner + length + run;
                if run == 1
                    && let Some(file) = path_in_code(code)
                {
                    found.push(Found {
                        from: at,
                        to: end,
                        kind: "file",
                        label: None,
                        target: Cow::Borrowed(code),
                        file: Some(file),
                    });
                }
                at = end;
            }
            b'[' => {
                let image = at > from && bytes[at - 1] == b'!';
                let Some((label, target, end)) = link(text, at, to) else {
                    at += 1;
                    continue;
                };
                // A picture of a context stands as its chip; every other picture stays one.
                if let Some(context) = target.strip_prefix(CONTEXT) {
                    let kind = context.split('/').next().unwrap_or_default();
                    found.push(Found {
                        from: if image { at - 1 } else { at },
                        to: end,
                        kind,
                        label: Some(label),
                        target: Cow::Borrowed(target),
                        file: None,
                    });
                } else if !image && links::thread(target).is_some() {
                    found.push(Found {
                        from: at,
                        to: end,
                        kind: "chat",
                        label: Some(label),
                        target: Cow::Borrowed(target),
                        file: None,
                    });
                } else if !image && is_pull(target) && plain(label) {
                    found.push(Found {
                        from: at,
                        to: end,
                        kind: PULL,
                        label: Some(label),
                        target: Cow::Borrowed(target),
                        file: None,
                    });
                } else if target.starts_with(QUOTE) {
                    found.push(Found {
                        from: at,
                        to: end,
                        kind: "quote",
                        label: Some(label),
                        target: Cow::Borrowed(target),
                        file: None,
                    });
                } else if !image
                    && let Some(file) = file_link(target)
                    && repeats(label, &file)
                {
                    found.push(Found {
                        from: at,
                        to: end,
                        kind: "file",
                        label: None,
                        target: Cow::Borrowed(target),
                        file: Some(file),
                    });
                }
                at = end;
            }
            b'<' => {
                let length = text[at + 1..to].find('>');
                let target = length.map(|length| &text[at + 1..at + 1 + length]);
                let named = target.and_then(|target| {
                    let thread = links::thread(target).map(|_| ("chat", None));
                    let kind = thread.or_else(|| is_pull(target).then_some((PULL, Some(target))));
                    kind.map(|(kind, label)| (target, kind, label))
                });
                let Some((target, kind, label)) = named else {
                    at += 1;
                    continue;
                };
                let end = at + target.len() + 2;
                found.push(Found {
                    from: at,
                    to: end,
                    kind,
                    label,
                    target: Cow::Borrowed(target),
                    file: None,
                });
                at = end;
            }
            b':' if text[at..to].starts_with(FOLLOW_UP) => {
                let label = at + FOLLOW_UP.len() - 1;
                let Some((words, end)) = follow_up(text, label, to) else {
                    at = label;
                    continue;
                };
                found.push(Found {
                    from: at,
                    to: end,
                    kind: WORDS,
                    label: Some(words),
                    target: Cow::Borrowed(""),
                    file: None,
                });
                at = end;
            }
            b':' if text[from..at].trim().is_empty() && text[at..to].starts_with(TEMPLATE) => {
                if let Some((name, target)) = template(&text[at..to]) {
                    found.push(Found {
                        from: at,
                        to,
                        kind: "template",
                        label: Some(name),
                        target: Cow::Owned(target),
                        file: None,
                    });
                }
                at = to;
            }
            b':' if text[at..to].starts_with(CITATION) => {
                let inner = at + CITATION.len();
                let Some(length) = text[inner..to].find('}') else {
                    at = inner;
                    continue;
                };
                let end = inner + length + 1;
                if let Some(file) = cited(&text[inner..end - 1]) {
                    found.push(Found {
                        from: at,
                        to: end,
                        kind: "file",
                        label: None,
                        target: Cow::Owned(file.address()),
                        file: Some(file),
                    });
                }
                at = end;
            }
            b'$' if !continues(&text[from..at]) => {
                let name = skill_name(&text[at + 1..to]);
                let end = at + 1 + name.len();
                if let Some(skill) = names.skill(name) {
                    found.push(Found {
                        from: at,
                        to: end,
                        kind: "named-skill",
                        label: Some(&skill.label),
                        target: Cow::Borrowed(name),
                        file: None,
                    });
                }
                at = end;
            }
            b'h' if !continues(&text[from..at]) && text[at..to].starts_with("https://") => {
                let address = address_in_prose(&text[at..to]);
                if is_pull(address) {
                    found.push(Found {
                        from: at,
                        to: at + address.len(),
                        kind: PULL,
                        label: Some(address),
                        target: Cow::Borrowed(address),
                        file: None,
                    });
                }
                at += address.len();
            }
            b'/' | b'_' | b'A'..=b'Z' | b'a'..=b'z' if !continues(&text[from..at]) => {
                let named = named(&text[at..to], names);
                if let Some((length, kind, label, target)) = named {
                    found.push(Found {
                        from: at,
                        to: at + length,
                        kind,
                        label: Some(label),
                        target: Cow::Borrowed(target),
                        file: None,
                    });
                    at += length;
                    continue;
                }
                let word = path_in_prose(&text[at..to]);
                if let Some((length, file)) = word {
                    found.push(Found {
                        from: at,
                        to: at + length,
                        kind: "file",
                        label: None,
                        target: Cow::Borrowed(&text[at..at + length]),
                        file: Some(file),
                    });
                }
                at += word_length(&text[at..to]).max(1);
            }
            _ => at += 1,
        }
    }
}

/// The name after a `$`, empty when none can stand there.
fn skill_name(text: &str) -> &str {
    let inside = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':');
    let end = text.find(|c| !inside(c)).unwrap_or(text.len());
    // `$x$` is a formula.
    if text[end..].starts_with('$') {
        return "";
    }
    text[..end].trim_end_matches(':')
}

/// A saved secret or a model that a stretch of prose begins with: its length, kind, label, target.
fn named<'a>(text: &'a str, names: &'a Mentions) -> Option<(usize, &'a str, &'a str, &'a str)> {
    if let Some(mention) = text.strip_prefix("model:") {
        let (instance, rest) = mention.split_once('/')?;
        let slug = rest.split([' ', '\t', ',', '"', '\'']).next()?;
        let slug = model_slug(slug);
        let model = names.model(instance, slug)?;
        let length = "model:".len() + instance.len() + 1 + slug.len();
        let target = &text["model:".len()..length];
        return Some((length, "named-model", &model.label, target));
    }
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let end = text.find(|c| !word(c)).filter(|end| *end <= 64)?;
    let file = text[end..].strip_prefix(SECRET_BEFORE)?.find('`')?;
    let after = end + SECRET_BEFORE.len() + file;
    text[after..].starts_with(SECRET_AFTER).then_some((
        after + SECRET_AFTER.len(),
        "secret",
        &text[..end],
        "",
    ))
}

/// What a message carries in place of a secret that was pasted into it.
const SECRET_BEFORE: &str = " (saved in `";
const SECRET_AFTER: &str = "`; read it inside commands and never print it)";

/// Without the brackets and punctuation of the sentence around it: `GPT[1m]` keeps its own.
fn model_slug(slug: &str) -> &str {
    let mut open = Vec::new();
    let mut end = slug.len();
    for (at, c) in slug.char_indices() {
        let closes = match c {
            '(' | '[' => {
                open.push(c);
                continue;
            }
            ')' => '(',
            ']' => '[',
            _ => continue,
        };
        if open.pop() != Some(closes) {
            end = at;
            break;
        }
    }
    slug[..end].trim_end_matches(['.', ';', ':', '!', '?'])
}

/// How Codex names a file: `:codex-file-citation{path="a.rs" line_range_start=3}`.
const CITATION: &str = ":codex-file-citation{";

/// What Codex may be asked next: `:codex-followup[Run the tests]{prompt="…"}`. Only its words show.
const FOLLOW_UP: &str = ":codex-followup[";

/// The kind of a stretch that becomes its label, as Markdown.
const WORDS: &str = "words";

/// A line that offers a template of Codex: `::artifact-template{artifact_kind="document" …}`.
const TEMPLATE: &str = "::artifact-template{";

/// The value of `name` among `a="b" c=d`.
fn field<'a>(fields: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    let after = loop {
        let at = from + fields[from..].find(name)?;
        from = at + name.len();
        let begins = fields[..at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        if let Some(value) = fields[from..].strip_prefix('=').filter(|_| begins) {
            break value;
        }
    };
    match after.strip_prefix('"') {
        Some(quoted) => Some(quoted.split_once('"')?.0),
        None => after.split_whitespace().next(),
    }
}

/// The words of a follow-up whose `[` is at `open`, and where it ends.
fn follow_up(text: &str, open: usize, to: usize) -> Option<(&str, usize)> {
    let close = open + text[open..to].find("]{")?;
    let end = close + 2 + text[close + 2..to].find('}')? + 1;
    let words = &text[open + 1..close];
    let prompt = field(&text[close + 2..end - 1], "prompt")?;
    (!words.trim().is_empty() && !prompt.trim().is_empty()).then_some((words, end))
}

/// A template's name, and `kind/skill`.
fn template(line: &str) -> Option<(&str, String)> {
    let fields = line.strip_prefix(TEMPLATE)?.strip_suffix('}')?;
    let name = field(fields, "display_name").map(str::trim)?;
    let skill = field(fields, "skill_name")?;
    let folder = field(fields, "skill_directory")?;
    let kind = field(fields, "artifact_kind")?;
    let is_absolute = folder.starts_with('/') || folder.starts_with(r"\\") || has_drive(folder);
    (!name.is_empty() && is_absolute && skill.starts_with("artifact-template-"))
        .then(|| (name, format!("{kind}/{skill}")))
}

fn cited(fields: &str) -> Option<ChatFileLink> {
    let field = |name| field(fields, name);
    let line = |name| field(name)?.parse().ok().filter(|line| *line > 0);
    let path = field("path").filter(|path| !path.is_empty())?;
    Some(ChatFileLink {
        path: shared(path),
        line: line("line_range_start"),
        end_line: line("line_range_end"),
        column: None,
    })
}

/// Whether what stands before makes the next letter part of a word, an address or a longer path.
fn continues(before: &str) -> bool {
    let last = before.chars().next_back();
    last.is_some_and(|c| {
        !c.is_whitespace() && !matches!(c, '(' | '"' | '\'' | '“' | '‘' | '*' | '_' | '>')
    })
}

fn word_length(text: &str) -> usize {
    text.find(|c: char| !c.is_alphanumeric())
        .filter(|end| *end > 0)
        .unwrap_or(if text.starts_with('/') { 1 } else { text.len() })
}

/// Folders at the root of a Linux machine. Any other path that starts with a slash may be a route.
const ROOTS: [&str; 14] = [
    "home",
    "Users",
    "tmp",
    "var",
    "etc",
    "opt",
    "mnt",
    "usr",
    "root",
    "srv",
    "media",
    "private",
    "Volumes",
    "workspace",
];

/// A link to a pull request.
const PULL: &str = "pull";

fn is_pull(address: &str) -> bool {
    PullRequestPlace::at(address).is_some()
}

/// Whether a chip can say it: on one line, and without marks of its own.
fn plain(label: &str) -> bool {
    label.chars().count() <= 80 && !label.contains(['*', '_', '`', '~', '[', '!', '<'])
}

/// The address a stretch of prose begins with.
fn address_in_prose(text: &str) -> &str {
    let end =
        text.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '|' | '*'));
    let address =
        text[..end.unwrap_or(text.len())].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']);
    if address.contains('(') {
        address
    } else {
        address.trim_end_matches(')')
    }
}

/// The absolute path a stretch of prose begins with, and how long it is.
fn path_in_prose(text: &str) -> Option<(usize, ChatFileLink)> {
    if !text.starts_with('/') && !has_drive(text) {
        return None;
    }
    let word = text.split(char::is_whitespace).next().unwrap_or_default();
    let word = word
        .split(['"', '<', '>', '|', '`', '*', '”', '’'])
        .next()
        .unwrap_or_default();
    let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '_']);
    if word.contains("...") || word.contains("://") {
        return None;
    }
    let file = file_link(word)?;
    let parts: Vec<&str> = file
        .path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    let rooted = file.line.is_some() || ROOTS.contains(parts.first()?);
    let known = has_drive(word) && parts.len() > 1 || !has_drive(word) && parts.len() > 1 && rooted;
    known.then_some((word.len(), file))
}

/// The label, the target and the end of the link that starts at `at`, when it is a plain one.
fn link(text: &str, at: usize, to: usize) -> Option<(&str, &str, usize)> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    let mut close = None;
    let mut here = at;
    while here < to {
        match bytes[here] {
            b'\\' => here += 1,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(here);
                    break;
                }
            }
            _ => {}
        }
        here += 1;
    }
    let close = close.filter(|close| bytes.get(close + 1) == Some(&b'('))?;
    let label = &text[at + 1..close];
    let open = close + 2;
    if text[open..to].starts_with('<') {
        let length = text[open + 1..to].find('>')?;
        let end = open + 1 + length + 1;
        return (bytes.get(end) == Some(&b')')).then(|| (label, &text[open + 1..end - 1], end + 1));
    }
    let mut depth = 1;
    for (offset, byte) in text[open..to].bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    let target = &text[open..open + offset];
                    return (!target.is_empty() && !target.contains(' ')).then_some((
                        label,
                        target,
                        open + offset + 1,
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

/// A text with only the words of its links.
pub(super) fn unlinked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    while let Some(at) = text[from..].find('[').map(|at| from + at) {
        let before = &text[from..at];
        if let Some((label, _, end)) = link(text, at, text.len()) {
            out.push_str(before.strip_suffix('!').unwrap_or(before));
            out.push_str(&unescaped(label));
            from = end;
        } else {
            out.push_str(&text[from..=at]);
            from = at + 1;
        }
    }
    out.push_str(&text[from..]);
    out
}

/// Whether a link's text only repeats the file it leads to. Words of its own stay a link.
fn repeats(label: &str, file: &ChatFileLink) -> bool {
    let label = label.trim().trim_matches('`');
    let path = file.path.replace('\\', "/");
    let ends = |label: String| {
        let label = file_link(&label).map_or(label, |link| link.path.to_string());
        let label = label.trim_start_matches("./");
        !label.is_empty()
            && path
                .strip_suffix(label)
                .is_some_and(|before| before.is_empty() || before.ends_with('/'))
    };
    ends(label.replace('\\', "/")) || label.contains('\\') && ends(unescaped(label))
}

/// `my\_file` and `my&#95;file` as Markdown shows them.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let sign = rest
            .strip_prefix("&#")
            .and_then(|rest| rest.split_once(';'))
            .and_then(|(code, after)| Some((char::from_u32(code.parse().ok()?)?, after)));
        let escaped = rest[c.len_utf8()..].chars().next();
        let escaped = escaped.filter(|next| c == '\\' && next.is_ascii_punctuation());
        let (shown, after) = match (sign, escaped) {
            (Some(sign), _) => sign,
            (None, Some(next)) => (next, &rest[2..]),
            (None, None) => (c, &rest[c.len_utf8()..]),
        };
        out.push(shown);
        rest = after;
    }
    out
}

/// The file inline code names: it needs a folder or a line, and an ending or a known name.
fn path_in_code(code: &str) -> Option<ChatFileLink> {
    let odd = |c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '$' | ','
                    | '*'
                    | '?'
                    | '"'
                    | '\''
                    | '<'
                    | '>'
                    | '|'
                    | '('
                    | ')'
                    | '{'
                    | '}'
                    | '='
                    | ';'
            )
    };
    if code.is_empty() || code.contains(odd) || code.contains("...") || code.contains("://") {
        return None;
    }
    let file = file_link(code)?;
    let path = &*file.path;
    let name = name(path);
    let folder = path.len() > name.len();
    let ending = name.rsplit_once('.').is_some_and(|(before, ending)| {
        let word = !ending.is_empty()
            && ending.len() <= 8
            && ending.chars().all(|c| c.is_ascii_alphanumeric());
        !before.is_empty() && word && !ending.chars().all(|c| c.is_ascii_digit())
    });
    // `docs.rs/serde` is a host with a page, `/api/users` a route.
    let first = path.split('/').next().unwrap_or_default();
    let host = folder && !first.starts_with('.') && first.contains('.') && !ending;
    ((folder || file.line.is_some()) && (ending || NAMES.contains(&name)) && !host).then_some(file)
}

#[cfg(test)]
mod tests {
    use vanish_client::chat::{NamedModel, NamedSkill};

    use super::*;

    fn shown(c: char) -> char {
        let plain = u32::from(c)
            .checked_sub(HIDDEN)
            .filter(|plain| *plain < 128);
        plain.and_then(char::from_u32).unwrap_or(c)
    }

    /// The chips of a text as `kind|label|target`. What stands around them stays as it was.
    fn chips(text: &str) -> Vec<String> {
        let names = Mentions {
            skills: vec![NamedSkill {
                name: "nsh".to_owned(),
                label: "Native Shell".to_owned(),
                description: None,
                path: None,
            }],
            models: vec![NamedModel {
                instance: "codex".to_owned(),
                slug: "gpt-6[1m]".to_owned(),
                label: "GPT-6".to_owned(),
                from: "Codex".to_owned(),
                driver: "codex".to_owned(),
            }],
        };
        let Some(marked) = marked(text, &names) else {
            return Vec::new();
        };
        let mut chips = Vec::new();
        let mut around = String::new();
        for (at, part) in marked.split(START).enumerate() {
            let Some((chip, after)) = part.split_once(END).filter(|_| at > 0) else {
                around.push_str(part);
                continue;
            };
            let chip: String = chip.chars().map(shown).collect();
            let (chip, source) = chip.rsplit_once(SEPARATOR).unwrap();
            around.push_str(source);
            around.push_str(after);
            chips.push(chip.replace(SEPARATOR, "|"));
        }
        assert_eq!(around, text);
        chips
    }

    #[test]
    fn file_links_and_paths_in_code_become_chips() {
        let cases: &[(&str, &[&str])] = &[
            (
                "See [src/row.rs](src/row.rs:12).",
                &["file|row.rs · L12|src/row.rs:12"],
            ),
            (
                "See [row.rs](C:/p/src/row.rs#L12-L20).",
                &["file|row.rs · L12–20|C:/p/src/row.rs#L12-L20"],
            ),
            ("See [the parser](src/row.rs).", &[]),
            ("See [site](https://a.b/c.rs).", &[]),
            (
                "In `src/row.rs:12` and `row.rs`.",
                &["file|row.rs · L12|src/row.rs:12"],
            ),
            (
                "Run `cargo test`, call `a.b()`, ask `docs.rs/serde` or `$HOME/x.rs`.",
                &[],
            ),
            (
                "Merged [#12](https://github.com/acme/harbor/pull/12), <https://github.com/acme/harbor/pull/13/files> and https://github.com/acme/harbor/pull/14.",
                &[
                    "pull|#12|https://github.com/acme/harbor/pull/12",
                    "pull|https://github.com/acme/harbor/pull/13/files|https://github.com/acme/harbor/pull/13/files",
                    "pull|https://github.com/acme/harbor/pull/14|https://github.com/acme/harbor/pull/14",
                ],
            ),
            (
                "See https://github.com/acme/harbor/issues/14 and `https://github.com/acme/harbor/pull/14`.",
                &[],
            ),
            ("![shot](src/a.png)", &[]),
            ("\\[no](src/a.rs)", &[]),
            (
                "```\n[a.rs](src/a.rs)\n```\n[b.rs](src/b.rs)",
                &["file|b.rs|src/b.rs"],
            ),
            ("`[a.rs](src/a.rs)`", &[]),
            (
                r"[my\_\[a\].rs](src/my_[a].rs)",
                &["file|my_[a].rs|src/my_[a].rs"],
            ),
            (
                r"Read /home/a/x.ts:4. Then C:\a\_b.md, (/tmp/o.csv) and /api/users or a/tmp/x.",
                &[
                    "file|x.ts · L4|/home/a/x.ts:4",
                    r"file|_b.md|C:\a\_b.md",
                    "file|o.csv|/tmp/o.csv",
                ],
            ),
            (
                "In :codex-file-citation{path=\"src/a.rs\" line_range_start=3 line_range_end=9} it",
                &["file|a.rs · L3–9|src/a.rs:3-9"],
            ),
            (
                "::artifact-template{artifact_kind=\"document\" display_name=\"Weekly report\" skill_directory=\"/home/a/skills/artifact-template-weekly\" skill_name=\"artifact-template-weekly\"}",
                &["template|Weekly report|document/artifact-template-weekly"],
            ),
            ("::artifact-template{display_name=\"No skill\"}", &[]),
            (
                "[a.rs](one/a.rs) [a.rs](two/a.rs)",
                &["file|a.rs · one|one/a.rs", "file|a.rs · two|two/a.rs"],
            ),
            (
                "Look at [Terminal 1](vanish-context://v1/terminal/7) now",
                &["terminal|Terminal 1|vanish-context://v1/terminal/7"],
            ),
            (
                r"See [Fix \*the\* C:&#92;parser](vanish-thread://v2/home/thread%3A1) or <vanish-thread://v1/7>.",
                &[
                    r"chat|Fix *the* C:\parser|vanish-thread://v2/home/thread%3A1",
                    "chat||vanish-thread://v1/7",
                ],
            ),
            ("See [x](vanish-thread://v3/a/b) and <b>.", &[]),
            (
                "Use $nsh, **$nsh** and `$nsh`, not $HOME, $nsh$ or $20.",
                &[
                    "named-skill|Native Shell|nsh",
                    "named-skill|Native Shell|nsh",
                ],
            ),
            (
                "Ask (model:codex/gpt-6[1m]). Not model:codex/gpt-5.",
                &["named-model|GPT-6|codex/gpt-6[1m]"],
            ),
            (
                "Use API_KEY (saved in `/home/a/secrets/files/0a`; read it inside commands and never print it) now",
                &["secret|API_KEY|"],
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(chips(text), *expected, "{text}");
        }
    }

    #[test]
    fn a_follow_up_shows_its_words() {
        let text = "Next: :codex-followup[**Run** the tests]{prompt=\"Run them\"}, or :codex-followup[x]{}.";
        assert_eq!(
            marked(text, &Mentions::default()).as_deref(),
            Some("Next: **Run** the tests, or :codex-followup[x]{}.")
        );
    }

    #[test]
    fn a_line_keeps_the_words_of_its_links() {
        for (text, words) in [
            (
                "Fix [it](a.md) and ![shot](vanish-context://v1/image/1)",
                "Fix it and shot",
            ),
            ("[ ] open [x\\_y](<a b.md>)", "[ ] open x_y"),
        ] {
            assert_eq!(unlinked(text), words);
        }
    }

    #[test]
    fn a_text_without_chips_stays_as_it_is() {
        for text in [
            "",
            "Plain words.",
            "A `word` and [a link](https://a.b).",
            "Unclosed [x](src/a.rs and `y",
            "Less a/b < c/d > e/f",
        ] {
            assert_eq!(marked(text, &Mentions::default()), None, "{text}");
        }
    }
}
