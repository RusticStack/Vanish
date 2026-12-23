//! The icon a project shows: the one it is given, a well-known file, or the one its
//! page source declares.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use regex::Regex;

use crate::assets::decode_component;
use crate::blocking;
use crate::paths;
use crate::root::{normalize_root, resolve_within};

/// The file name in a favicon URL when a project has no icon.
pub const FALLBACK_MARKER: &str = "project-favicon-missing";

const CAPACITY: usize = 512;
const SCAN_BYTES: u64 = 128 * 1024;
const FOUND_TTL: Duration = Duration::from_secs(10 * 60);
const MISSING_TTL: Duration = Duration::from_secs(60);

const CANDIDATES: &[&str] = &[
    "favicon.svg",
    "favicon.ico",
    "favicon.png",
    "public/favicon.svg",
    "public/favicon.ico",
    "public/favicon.png",
    "web/public/favicon.svg",
    "web/public/favicon.ico",
    "web/public/favicon.png",
    "app/favicon.ico",
    "app/favicon.png",
    "app/icon.svg",
    "app/icon.png",
    "app/icon.ico",
    "src/favicon.ico",
    "src/favicon.svg",
    "src/app/favicon.ico",
    "src/app/icon.svg",
    "src/app/icon.png",
    "assets/icon.svg",
    "assets/icon.png",
    "assets/logo.svg",
    "assets/logo.png",
    ".idea/icon.svg",
];
const SOURCE_FILES: &[&str] = &[
    "index.html",
    "public/index.html",
    "app/routes/__root.tsx",
    "src/routes/__root.tsx",
    "app/root.tsx",
    "src/root.tsx",
    "src/index.html",
    "web/index.html",
];
const FALLBACK_CANDIDATES: &[&str] = &[
    "web/favicon.png",
    "static/favicon.svg",
    "static/favicon.ico",
    "static/favicon.png",
    "src/lib/assets/favicon.svg",
];

fn pattern(source: &str) -> Option<Regex> {
    Regex::new(source).ok()
}

static ICON_REL: LazyLock<Option<Regex>> = LazyLock::new(|| {
    pattern(
        r#"(?i)(?:^|[\s,{]|\*/)(?:"rel"|'rel'|rel)\s*:\s*(?:"(?:[^"]*[\t\n\f\r ])?icon[\t\n\f\r "]|'(?:[^']*[\t\n\f\r ])?icon[\t\n\f\r '])"#,
    )
});
static ICON_HREF: LazyLock<Option<Regex>> = LazyLock::new(|| {
    pattern(
        r#"(?i)(?:^|[\s,{]|\*/)(?:"href"|'href'|href)\s*:\s*(?:"((?:\\[^?#]|[^"\\?#])+)|'((?:\\[^?#]|[^'\\?#])+))"#,
    )
});

fn is_space(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | 0x0c | b'\r' | b' ')
}

fn skip_spaces(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).copied().is_some_and(is_space) {
        at += 1;
    }
    at
}

/// Past the closing quote of a string opening at `at`, if it is closed.
fn closed_quote(bytes: &[u8], at: usize) -> Option<usize> {
    let quote = *bytes.get(at).filter(|b| matches!(b, b'"' | b'\''))?;
    let length = bytes[at + 1..].iter().position(|&b| b == quote)?;
    Some(at + length + 2)
}

/// The `<link ...>` tags of a source, skipping HTML comments.
fn link_tags(source: &str) -> Vec<&str> {
    let bytes = source.as_bytes();
    let mut tags = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if rest[0] != b'<' {
            at += 1;
            continue;
        }
        if let Some(comment) = rest.strip_prefix(b"<!--") {
            let end = if comment.starts_with(b">") {
                5
            } else if comment.starts_with(b"->") {
                6
            } else {
                (0..comment.len())
                    .find_map(|i| {
                        let tail = &comment[i..];
                        if tail.starts_with(b"-->") {
                            Some(i + 7)
                        } else {
                            tail.starts_with(b"--!>").then_some(i + 8)
                        }
                    })
                    .unwrap_or(rest.len())
            };
            at += end;
            continue;
        }
        let is_link = rest.len() > 5
            && rest[1..5].eq_ignore_ascii_case(b"link")
            && !(rest[5].is_ascii_alphanumeric() || rest[5] == b'_');
        let mut end = None;
        let mut i = at + 5;
        while is_link && i < bytes.len() {
            match bytes[i] {
                b'<' => break,
                b'>' => {
                    end = Some(i + 1);
                    break;
                }
                // A quoted value may hold `<` and `>`.
                b'=' => i = closed_quote(bytes, skip_spaces(bytes, i + 1)).unwrap_or(i + 1),
                _ => i += 1,
            }
        }
        match end {
            Some(end) => {
                tags.push(&source[at..end]);
                at = end;
            }
            None => at += 1,
        }
    }
    tags
}

/// The first value of each attribute of a tag, and whether it was quoted.
fn attributes(tag: &str) -> HashMap<String, (&str, bool)> {
    let bytes = tag.as_bytes();
    let in_name = |b: u8| !is_space(b) && !matches!(b, b'"' | b'\'' | b'<' | b'>' | b'/' | b'=');
    let mut found = HashMap::new();
    let mut at = 5;
    while at < bytes.len() {
        if !in_name(bytes[at]) {
            at += 1;
            continue;
        }
        let start = at;
        while bytes.get(at).copied().is_some_and(in_name) {
            at += 1;
        }
        let name = tag[start..at].to_ascii_lowercase();
        let mut value = ("", false);
        let equals = skip_spaces(bytes, at);
        if bytes.get(equals) == Some(&b'=') {
            let from = skip_spaces(bytes, equals + 1);
            if let Some(end) = closed_quote(bytes, from) {
                value = (&tag[from + 1..end - 1], true);
                at = end;
            } else {
                let length = bytes[from.min(bytes.len())..]
                    .iter()
                    .position(|&b| is_space(b) || b == b'>')
                    .unwrap_or(bytes.len().saturating_sub(from));
                if length > 0 {
                    value = (&tag[from..from + length], false);
                    at = from + length;
                }
            }
        }
        found.entry(name).or_insert(value);
    }
    found
}

/// HTML character references in an attribute. JSX only honours the ones ending in `;`.
fn decode_entities(value: &str, html: bool) -> String {
    if html {
        return htmlize::unescape_attribute(value).into_owned();
    }
    let mut pieces = value.split('&');
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let name_end = piece
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '#'))
            .unwrap_or(piece.len());
        let numeric = piece.starts_with('#');
        if numeric || piece.as_bytes().get(name_end) == Some(&b';') {
            out.push_str(&htmlize::unescape_attribute(format!("&{piece}")));
        } else {
            out.push('&');
            out.push_str(piece);
        }
    }
    out
}

enum Frame {
    Code { closes_on_brace: bool, depth: u32 },
    Template,
    Tag { closing: bool },
    Children,
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

/// Whether `<` at the start of `rest` opens a JSX element rather than a type argument.
fn opens_jsx(rest: &[u8]) -> bool {
    match rest.get(1) {
        Some(b'>') => true,
        Some(&c) if c.is_ascii_alphabetic() || c == b'_' || c == b'$' => {
            let mut at = 2;
            while rest.get(at).is_some_and(|&b| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.' | b':' | b'-')
            }) {
                at += 1;
            }
            while rest.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
            match &rest[at..] {
                [b',' | b'=', ..] => false,
                tail => {
                    !(tail.starts_with(b"extends")
                        && tail.get(7).is_some_and(u8::is_ascii_whitespace))
                }
            }
        }
        _ => false,
    }
}

fn quoted_end(source: &[u8], start: usize, javascript: bool) -> usize {
    let quote = source[start];
    let mut at = start + 1;
    while at < source.len() {
        let c = source[at];
        if c == quote {
            return at + 1;
        }
        if javascript && c == b'\\' {
            at += 1;
        } else if javascript && c == b'\n' {
            return at;
        }
        at += 1;
    }
    source.len()
}

fn regex_literal_end(source: &[u8], start: usize) -> Option<usize> {
    let mut in_class = false;
    let mut at = start + 1;
    while at < source.len() {
        match source[at] {
            b'\n' => return None,
            b'\\' => at += 1,
            b'[' => in_class = true,
            b']' => in_class = false,
            b'/' if !in_class => return Some(at + 1),
            _ => {}
        }
        at += 1;
    }
    None
}

/// Blanks the comments of a JavaScript or JSX source, so commented-out icons are not used.
fn mask_comments(source: &str) -> String {
    const EXPRESSION_KEYWORDS: &[&[u8]] = &[
        b"await",
        b"case",
        b"default",
        b"delete",
        b"do",
        b"else",
        b"in",
        b"instanceof",
        b"new",
        b"of",
        b"return",
        b"throw",
        b"typeof",
        b"void",
        b"yield",
    ];
    const STATEMENT_HEADS: &[&[u8]] = &[b"for", b"if", b"while", b"with"];
    let bytes = source.as_bytes();
    let mut kept = Vec::with_capacity(bytes.len());
    let mut kept_until = 0;
    let mut at = 0;
    let mut expression_next = true;
    let mut last_word: Option<&[u8]> = None;
    let mut statement_heads = Vec::new();
    let mut no_regex_before = 0;
    let mut stack = vec![Frame::Code {
        closes_on_brace: false,
        depth: 0,
    }];
    let expression = || Frame::Code {
        closes_on_brace: true,
        depth: 0,
    };
    let comment_end = |at: usize| -> Option<usize> {
        let find = |needle: &[u8], from: usize| {
            bytes
                .get(from..)?
                .windows(needle.len())
                .position(|window| window == needle)
                .map(|offset| from + offset)
        };
        match bytes.get(at..at + 2)? {
            b"//" => Some(find(b"\n", at).unwrap_or(bytes.len())),
            b"/*" => Some(find(b"*/", at + 2).map_or(bytes.len(), |close| close + 2)),
            _ => None,
        }
    };
    while at < bytes.len() {
        let c = bytes[at];
        let next = bytes.get(at + 1).copied();
        match stack.last_mut() {
            Some(Frame::Template) => {
                if c == b'`' {
                    stack.pop();
                    expression_next = false;
                } else if c == b'$' && next == Some(b'{') {
                    stack.push(expression());
                    expression_next = true;
                    at += 1;
                } else if c == b'\\' {
                    at += 1;
                }
                at += 1;
            }
            Some(Frame::Children) => {
                if c == b'{' {
                    stack.push(expression());
                    expression_next = true;
                } else if c == b'<' {
                    let closing = next == Some(b'/');
                    stack.push(Frame::Tag { closing });
                    at += usize::from(closing);
                }
                at += 1;
            }
            Some(&mut Frame::Tag { closing }) => {
                if let Some(end) = comment_end(at) {
                    kept.extend_from_slice(&bytes[kept_until..at]);
                    kept.push(b' ');
                    at = end;
                    kept_until = end;
                    continue;
                }
                if c == b'"' || c == b'\'' {
                    at = quoted_end(bytes, at, false);
                    continue;
                }
                let self_closing = c == b'/' && next == Some(b'>');
                if c == b'{' {
                    stack.push(expression());
                    expression_next = true;
                } else if self_closing || (c == b'>' && closing) {
                    stack.pop();
                    if !self_closing && matches!(stack.last(), Some(Frame::Children)) {
                        stack.pop();
                    }
                    expression_next = false;
                    at += usize::from(self_closing);
                } else if c == b'>'
                    && let Some(frame) = stack.last_mut()
                {
                    *frame = Frame::Children;
                }
                at += 1;
            }
            frame => {
                if let Some(end) = comment_end(at) {
                    kept.extend_from_slice(&bytes[kept_until..at]);
                    kept.push(b' ');
                    at = end;
                    kept_until = end;
                    continue;
                }
                if c == b'"' || c == b'\'' {
                    at = quoted_end(bytes, at, true);
                    expression_next = false;
                    continue;
                }
                if is_word(c) {
                    let start = at;
                    while bytes.get(at).copied().is_some_and(is_word) {
                        at += 1;
                    }
                    let member = start > 0 && bytes[start - 1] == b'.';
                    last_word = (!member).then(|| &bytes[start..at]);
                    expression_next =
                        last_word.is_some_and(|word| EXPRESSION_KEYWORDS.contains(&word));
                    continue;
                }
                if c == b'/' && expression_next && at >= no_regex_before {
                    if let Some(end) = regex_literal_end(bytes, at) {
                        at = end;
                        expression_next = false;
                        continue;
                    }
                    no_regex_before = bytes[at..]
                        .iter()
                        .position(|&b| b == b'\n')
                        .map_or(bytes.len(), |offset| at + offset);
                }
                let (closes_on_brace, depth) = match frame {
                    Some(Frame::Code {
                        closes_on_brace,
                        depth,
                    }) => (*closes_on_brace, depth),
                    _ => break,
                };
                if c == b'`' {
                    stack.push(Frame::Template);
                } else if c == b'<' && expression_next && opens_jsx(&bytes[at..]) {
                    stack.push(Frame::Tag { closing: false });
                } else if c == b'}' && closes_on_brace && *depth == 0 {
                    stack.pop();
                    expression_next = false;
                } else if !(c.is_ascii_whitespace() || c == 0x0b) {
                    match c {
                        b'{' => *depth += 1,
                        b'}' => *depth = depth.saturating_sub(1),
                        b'(' => statement_heads
                            .push(last_word.is_some_and(|word| STATEMENT_HEADS.contains(&word))),
                        _ => {}
                    }
                    expression_next = if c == b')' {
                        statement_heads.pop().unwrap_or(false)
                    } else {
                        c != b']'
                    };
                    last_word = None;
                }
                at += 1;
            }
        }
    }
    kept.extend_from_slice(&bytes[kept_until.min(bytes.len())..]);
    String::from_utf8_lossy(&kept).into_owned()
}

fn unescape_string(value: &str, quote: char) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => {
                let escaped = chars.next();
                if escaped != Some(quote) {
                    out.push('\\');
                }
                out.extend(escaped);
            }
            (other, false) => out.push(other),
        }
    }
    out
}

/// The icon paths a page or a root component declares, in order.
fn icon_hrefs(text: &str, html: bool) -> Vec<String> {
    let masked;
    let source = if html {
        text
    } else {
        masked = mask_comments(text);
        &masked
    };
    let mut hrefs = Vec::new();
    for tag in link_tags(source) {
        let attributes = attributes(tag);
        let Some(&(rel, _)) = attributes.get("rel") else {
            continue;
        };
        let rel = if html {
            decode_entities(rel, true)
        } else {
            rel.to_owned()
        };
        let icon = rel
            .to_lowercase()
            .split(['\t', '\n', '\x0c', '\r', ' '])
            .any(|token| token == "icon");
        match attributes.get("href") {
            Some(&(value, quoted)) if icon && (quoted || !value.starts_with('{')) => {
                let decoded = decode_entities(value, html);
                let path = decoded.split(['?', '#']).next().unwrap_or_default();
                if !path.is_empty() {
                    hrefs.push(path.to_owned());
                }
            }
            _ => {}
        }
    }
    // Object literals such as `{ rel: "icon", href: "/x.svg" }`.
    let (Some(rel), Some(href)) = (ICON_REL.as_ref(), ICON_HREF.as_ref()) else {
        return hrefs;
    };
    for run in source.split('}') {
        if !rel.is_match(run) {
            continue;
        }
        if let Some(found) = href.captures(run) {
            if let Some(value) = found.get(1) {
                hrefs.push(unescape_string(value.as_str(), '"'));
            } else if let Some(value) = found.get(2) {
                hrefs.push(unescape_string(value.as_str(), '\''));
            }
        }
    }
    hrefs
}

/// `path.join` of relative parts: a leading `..` survives, to be refused later.
fn join_relative(parts: &[&str]) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in parts.iter().flat_map(|part| part.split(['/', '\\'])) {
        match part {
            "" | "." => {}
            ".." if out.last().is_some_and(|last| *last != "..") => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out.join("/")
}

/// Where a declared href may live in the project.
fn href_candidates(href: &str, source_file: &str) -> Vec<String> {
    let href = href.trim();
    let scheme = href.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    if scheme || href.starts_with("//") {
        return Vec::new();
    }
    let rootless = href.strip_prefix('/').unwrap_or(href);
    let clean = decode_component(rootless).unwrap_or_else(|| rootless.to_owned());
    if clean.contains('\0') {
        return Vec::new();
    }
    let mut candidates = vec![join_relative(&["public", &clean]), clean.clone()];
    if let Some((folder, name)) = source_file.rsplit_once('/')
        && name.ends_with(".html")
    {
        let public = if href.starts_with('/') { "public" } else { "" };
        candidates.push(join_relative(&[folder, public, &clean]));
    }
    candidates
}

/// Whether there is a regular file at `path`. A missing one is not an error.
fn is_file(path: &str) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(info) => Ok(info.is_file()),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::InvalidInput
                    | io::ErrorKind::InvalidFilename
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

fn first_file<S: AsRef<str>>(root: &str, candidates: &[S]) -> io::Result<Option<String>> {
    for candidate in candidates {
        if let Ok(resolved) = resolve_within(root, candidate.as_ref())
            && is_file(&resolved.absolute)?
        {
            return Ok(Some(resolved.absolute));
        }
    }
    Ok(None)
}

fn icon_from_source(root: &str, source_file: &str) -> io::Result<Option<String>> {
    let Ok(source) = resolve_within(root, source_file) else {
        return Ok(None);
    };
    if !is_file(&source.absolute)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    File::open(&source.absolute)?
        .take(SCAN_BYTES)
        .read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let candidates: Vec<String> = icon_hrefs(text, source_file.ends_with(".html"))
        .iter()
        .flat_map(|href| href_candidates(href, source_file))
        .collect();
    first_file(root, &candidates)
}

fn find(root: &str, override_path: Option<&str>) -> io::Result<Option<String>> {
    if let Some(path) = override_path {
        let found = if paths::is_absolute(path) {
            is_file(path)?.then(|| path.to_owned())
        } else {
            first_file(root, &[path])?
        };
        if found.is_some() {
            return Ok(found);
        }
    }
    if let Some(path) = crate::project::load(root).and_then(|file| file.icon_path)
        && let Some(found) = first_file(root, &[path])?
    {
        return Ok(Some(found));
    }
    if let Some(found) = first_file(root, CANDIDATES)? {
        return Ok(Some(found));
    }
    for source_file in SOURCE_FILES {
        if let Some(found) = icon_from_source(root, source_file)? {
            return Ok(Some(found));
        }
    }
    first_file(root, FALLBACK_CANDIDATES)
}

type Key = (String, Option<String>);

/// Finds project icons and remembers the answers for a while.
#[derive(Default)]
pub struct Favicons {
    home: String,
    cache: Mutex<HashMap<Key, (Option<String>, Instant)>>,
}

impl Favicons {
    #[must_use]
    pub fn new(home: impl Into<String>) -> Self {
        Self {
            home: home.into(),
            cache: Mutex::default(),
        }
    }

    /// The absolute path of the project's icon file.
    pub fn resolve(&self, cwd: &str, override_path: Option<&str>) -> io::Result<Option<String>> {
        let key = (cwd.to_owned(), override_path.map(str::to_owned));
        let cached = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .filter(|(_, until)| *until > Instant::now())
            .map(|(found, _)| found.clone());
        if cached == Some(None) {
            return Ok(None);
        }
        let ((cwd, override_path), home) = (key.clone(), self.home.clone());
        let (found, hit) = blocking::run(&paths::expand_home(&cwd, &home), move || {
            if let Some(Some(found)) = cached
                && is_file(&found)?
            {
                return Ok((Some(found), true));
            }
            let found = match normalize_root(&cwd, &home, false) {
                Ok(root) => find(&root, override_path.as_deref())?,
                Err(crate::root::RootError::NotExists(_)) => None,
                Err(error) => return Err(io::Error::other(error)),
            };
            Ok((found, false))
        })??;
        if hit {
            return Ok(found);
        }
        let ttl = if found.is_some() {
            FOUND_TTL
        } else {
            MISSING_TTL
        };
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= CAPACITY {
            let now = Instant::now();
            cache.retain(|_, (_, until)| *until > now);
            if cache.len() >= CAPACITY {
                cache.clear();
            }
        }
        cache.insert(key, (found.clone(), Instant::now() + ttl));
        Ok(found)
    }

    pub fn invalidate(&self, cwd: &str) {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(root, _), _| root != cwd);
    }
}
