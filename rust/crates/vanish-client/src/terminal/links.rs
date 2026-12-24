//! Web addresses and file paths in printed text.
//!
//! The rules are those of `packages/terminal-ghostty/src/links.ts`; tests/fixtures/links.json holds
//! what it finds. They know no program: whatever printed a line, a path looks the same.

use std::sync::LazyLock;

use fancy_regex::{Regex, RegexBuilder};

/// A link under the pointer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkHit {
    /// A web address; otherwise a path, perhaps with `:line:column`, or a `file:` address.
    pub url: bool,
    pub target: String,
    /// The cells it covers: row on the screen, from and up to which cell.
    pub cells: Vec<(usize, usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Match {
    pub url: bool,
    pub text: String,
    /// Bytes of the line.
    pub start: usize,
    pub end: usize,
}

// Persian and other scripts join letters with zero-width characters.
const WORD: &str = r"\p{L}\p{M}\p{N}_\x{200C}\x{200D}";

struct Patterns {
    url: Regex,
    file_url: Regex,
    file_url_position: Regex,
    path: Regex,
    quoted: Regex,
    spaced: Regex,
    position: Regex,
    positioned: Regex,
}

fn build(pattern: &str) -> Regex {
    #[expect(clippy::expect_used, reason = "the patterns are constants and tested")]
    RegexBuilder::new(pattern)
        // A line can be long; a search that takes too long finds nothing.
        .backtrack_limit(200_000)
        .build()
        .expect("a valid pattern")
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    let first = format!(r"[{WORD}.~@$+\-]");
    let token_start = format!(r"(?<![{WORD}.~@$+\-/\\])");
    // Route folders such as `[id]` and `(home)` are part of a path; `a.ts[4]` is not.
    let route = format!(
        r"(?:\[{{1,2}}[{WORD}.\-]+\]{{1,2}}(?=[{WORD}./\\\-])|\([{WORD}.\-]+\)(?=[/\\]))"
    );
    let path_char = format!(r"(?:[{WORD}.~@$+\-#=%]|{route})");
    let position = r"(?::[0-9]+){0,2}";
    Patterns {
        url: build(&format!(
            r"(?i)https?://(?:[{WORD}\-.~:/?#@!$&*+,;=%]|\([^\s()]*\)|\[[^\s\[\]]*\])+(?<![.,:;!?*])"
        )),
        file_url: build(r#"(?i)file://[^\s"'`<>()]+(?<![.,:;!?*])"#),
        file_url_position: build(r":([0-9]+)(?::([0-9]+))?$"),
        // `dir/file`, `/dir`, `~/dir`, `../..` or `C:\dir`, or a lone `file.ext` before a position.
        path: build(&format!(
            r"{token_start}({route})?(?:(?:[A-Za-z]:|{first}+)?(?:[/\\]{path_char}+)+(?:(?<!\.)|(?<=[/\\]\.)|(?<=[/\\]\.\.))|{first}*\.\p{{L}}[{WORD}]*(?=:[0-9]|\([0-9]+[,:)]|[,:]?(?: on)? line [0-9])){position}"
        )),
        quoted: build(&format!(
            r#"(?<![{WORD}])(["'\x60])((?:(?!\1).)*?(?:[/\\](?:(?!\1).)*|\.\p{{L}}[{WORD}]*{position}))\1(?![{WORD}])"#
        )),
        // An unquoted path from a root may hold spaces, up to its file extension.
        spaced: build(&format!(
            r#"{token_start}(?:[A-Za-z]:|~|\.{{1,2}})?[/\\](?:[^\s:"'\x60<>|]| (?=[\p{{L}}\p{{N}}(\[]))+?\.\p{{L}}[{WORD}]*(?=\.?(?:[\s:,;()\]]|$)){position}"#
        )),
        // `(3,7)`, `(3:7)` or `(3)`, or `, line 3`, ` on line 3` and `: line 3`, after a path.
        position: build(
            r#"^(?:\(([0-9]+)(?:[,:] ?([0-9]+))?\)|["'`]?[,:]?(?: on)? line ([0-9]+)\b)"#,
        ),
        positioned: build(r":[0-9]+$"),
    }
});

pub(super) fn is_url(text: &str) -> bool {
    let bytes = text.as_bytes();
    ["http://", "https://"].iter().any(|scheme| {
        bytes
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme.as_bytes()))
    })
}

/// The links on a line. They may overlap; the first one that names a file is the link.
pub(super) fn extract(line: &str) -> Vec<Match> {
    let patterns = &*PATTERNS;
    let mut links = Vec::new();
    for found in patterns.url.find_iter(line).map_while(Result::ok) {
        links.push(Match {
            url: true,
            text: found.as_str().to_owned(),
            start: found.start(),
            end: found.end(),
        });
    }
    for found in patterns.file_url.find_iter(line).map_while(Result::ok) {
        let mut text = found.as_str().to_owned();
        if let Ok(Some(position)) = patterns.file_url_position.captures(found.as_str())
            && let (Some(whole), Some(row)) = (position.get(0), position.get(1))
        {
            text.truncate(whole.start());
            text.push_str("#L");
            text.push_str(row.as_str());
            if let Some(column) = position.get(2) {
                text.push('C');
                text.push_str(column.as_str());
            }
        }
        links.push(Match {
            url: false,
            text,
            start: found.start(),
            end: found.end(),
        });
    }
    let urls: Vec<(usize, usize)> = links.iter().map(|link| (link.start, link.end)).collect();
    let mut add = |path: &str, start: usize| {
        let end = start + path.len();
        if urls.iter().any(|&(from, to)| start < to && from < end) {
            return;
        }
        let mut text = path.to_owned();
        if !patterns.positioned.is_match(path).unwrap_or(false)
            && let Ok(Some(position)) = patterns.position.captures(&line[end..])
        {
            for part in [position.get(1).or(position.get(3)), position.get(2)]
                .into_iter()
                .flatten()
            {
                text.push(':');
                text.push_str(part.as_str());
            }
        }
        links.push(Match {
            url: false,
            text,
            start,
            end,
        });
    };
    // `path` already finds a quoted `dir/file` without these characters.
    for found in patterns.quoted.captures_iter(line).map_while(Result::ok) {
        if let Some(path) = found.get(2)
            && (path.as_str().contains([' ', ',', '\'']) || !path.as_str().contains(['/', '\\']))
        {
            add(path.as_str(), path.start());
        }
    }
    for found in patterns.spaced.find_iter(line).map_while(Result::ok) {
        if found.as_str().contains(' ') {
            add(found.as_str(), found.start());
        }
    }
    for found in patterns.path.captures_iter(line).map_while(Result::ok) {
        let Some(path) = found.get(0) else {
            continue;
        };
        add(path.as_str(), path.start());
        // It may be a tag instead, as in `[ERROR]src/a.ts`.
        if let Some(folder) = found.get(1) {
            add(
                &path.as_str()[folder.as_str().len()..],
                path.start() + folder.as_str().len(),
            );
        }
    }
    links
}
