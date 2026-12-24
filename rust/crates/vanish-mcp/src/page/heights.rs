//! Refuses heights that follow the viewport: the frame of a page follows its height.

use std::sync::LazyLock;

use regex::Regex;

use super::PageError;
use super::tags::{decoded, pattern};

/// The attributes of a start tag, where a quoted value may hold a `>`.
const ATTRIBUTES: &str =
    r#"(?:=[\t\n\x0c\r ]*(?:"[^"]*(?:"|$)|'[^']*(?:'|$)|[^\s>]*)|[^>])*"#;
/// `vmin` stays: the width of the frame caps it.
const LENGTH: &str = r"[+-]?(?:[0-9]+(?:\.[0-9]+)?|\.[0-9]+)(?:e[+-]?[0-9]+)?[sld]?v(?:h|b|max)";

/// The attributes and the code of a script, the code of a sheet, the attributes of another tag.
static SOURCES: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!(
        r"(?is)<!--(?:-?>|.*?(?:--!?>|$))|<script((?:[\s/]{ATTRIBUTES})?)(?:>|$)(.*?)(?:</script\s*>|$)|<style(?:[\s/]{ATTRIBUTES})?(?:>|$)(.*?)(?:</style\s*>|$)|<[a-z]({ATTRIBUTES})"
    ))
});
/// Other attributes are matched too, so that a title that mentions `style=` is none.
static STYLE_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)\sstyle\s*=\s*(?:"([^"]*)(?:"|$)|'([^']*)(?:'|$)|([^\s>]+))|=\s*(?:"[^"]*(?:"|$)|'[^']*(?:'|$)|[^\s>]*)"#,
    )
});
/// A script is no markup: every sheet or attribute it spells out counts.
static STYLE_IN_SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?is)<!--.*?(?:-->|$)|<style(?:[\s/][^>]*)?(?:>|$)(.*?)(?:</style\s*>|$)|\sstyle\s*=\s*(?:"([^"]*)(?:"|$)|'([^']*)(?:'|$)|([^\s>]+))"#,
    )
});
static IN_SCRIPT: LazyLock<Regex> = LazyLock::new(|| pattern(&format!("(?i)({LENGTH})")));
/// Escapes, addresses, comments and strings are matched whole, so that no length is found in them.
static IN_CSS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!(
        r#"(?is)\\.[a-z0-9_-]*|url\(\s*(?:[^)"'\s][^)]*)?\)?|/\*.*?(?:\*/|$)|"(?:\\(?:\r\n|.)|[^"\\\r\n\x0c])*"?|'(?:\\(?:\r\n|.)|[^'\\\r\n\x0c])*'?|({LENGTH})"#
    ))
});

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// The first length of `text` that is no part of a longer word, such as a class or base64.
fn length<'a>(text: &'a str, lengths: &Regex, joins: &[char]) -> Option<&'a str> {
    lengths.captures_iter(text).find_map(|found| {
        let length = found.get(1)?;
        let before = text.get(..length.start())?.chars().next_back();
        let after = text.get(length.end()..)?.chars().next();
        let part = before.is_some_and(|c| is_word(c) || joins.contains(&c))
            || after.is_some_and(is_word);
        (!part).then_some(length.as_str())
    })
}

fn in_css(css: &str) -> Option<String> {
    length(css, &IN_CSS, &['.', '+', '\\']).map(str::to_owned)
}

fn in_attributes(tag: &str) -> Option<String> {
    STYLE_ATTRIBUTE.captures_iter(tag).find_map(|found| {
        let style = found.iter().skip(1).flatten().next()?;
        in_css(&decoded(style.as_str()))
    })
}

/// What a script writes keeps the quotes of the script, so it is not read as CSS.
fn in_script(script: &str) -> Option<String> {
    STYLE_IN_SCRIPT.captures_iter(script).find_map(|found| {
        let style = found.iter().skip(1).flatten().next()?;
        length(style.as_str(), &IN_SCRIPT, &['.', '+', '\\', '/']).map(str::to_owned)
    })
}

pub(super) fn check(html: &str) -> Result<(), PageError> {
    let found = SOURCES.captures_iter(html).find_map(|source| {
        let part = |at| source.get(at).map(|part| part.as_str());
        match (part(2), part(3), part(4)) {
            (Some(script), _, _) => {
                in_attributes(part(1).unwrap_or_default()).or_else(|| in_script(script))
            }
            (_, Some(sheet), _) => in_css(sheet),
            (_, _, Some(tag)) => in_attributes(tag),
            _ => None,
        }
    });
    found.map_or(Ok(()), |found| Err(PageError::ViewportHeight(found)))
}
