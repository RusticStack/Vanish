//! The tags of a page, as a browser would find them: nothing in a comment, a script or a title is
//! one.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

use regex::{Captures, Regex};

#[allow(
    clippy::expect_used,
    reason = "constant patterns; the tests use them all"
)]
pub(super) fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("a constant pattern")
}

static TAG: LazyLock<Regex> = LazyLock::new(|| {
    let end = r#"(?:[^"'<>]|"[^"]*(?:"|$)|'[^']*(?:'|$))*(?:>|$)"#;
    pattern(&format!(
        r#"(?is)<!--(?:-?>|.*?(?:--!?>|$))|<(/?)([a-z][^\s"'<>/=]*){end}|<[!/?]{end}"#
    ))
});
/// Name and value, with its quotes.
pub(super) static ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"([^\s"'<>/=]+)(?:\s*=\s*("[^"]*(?:"|$)|'[^']*(?:'|$)|[^\s>]*))?"#));
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        "(?i)&(?:(amp|lt|gt|quot|apos|nbsp|sol|bsol|colon|period);|#(?:([0-9]+)|x([0-9a-f]+));?)",
    )
});

/// Elements whose text is code that can name an image.
const CODE: [&str; 2] = ["script", "style"];
const TEXT: [&str; 7] = [
    "textarea", "title", "xmp", "iframe", "noembed", "noframes", "noscript",
];

pub(super) struct Tag {
    pub name: String,
    pub closing: bool,
    pub at: Range<usize>,
    /// The code between this tag and its end.
    pub code: Option<Range<usize>>,
}

/// Where the element `name` that was opened before `from` ends.
fn end_of(html: &str, from: usize, name: &str) -> usize {
    let mut at = from;
    while let Some(found) = html.get(at..).and_then(|rest| rest.find("</")) {
        let start = at + found;
        let rest = html.as_bytes().get(start + 2..).unwrap_or_default();
        let named = rest
            .get(..name.len())
            .is_some_and(|found| found.eq_ignore_ascii_case(name.as_bytes()));
        if named
            && matches!(
                rest.get(name.len()),
                None | Some(b'>' | b'/' | b' ' | b'\t'..=b'\r')
            )
        {
            return start;
        }
        at = start + 2;
    }
    html.len()
}

pub(super) struct Tags<'a> {
    html: &'a str,
    from: usize,
}

pub(super) fn tags(html: &str) -> Tags<'_> {
    Tags { html, from: 0 }
}

impl Iterator for Tags<'_> {
    type Item = Tag;

    fn next(&mut self) -> Option<Tag> {
        loop {
            let found = TAG.captures_at(self.html, self.from)?;
            let whole = found.get(0)?;
            self.from = whole.end();
            let Some(name) = found.get(2) else {
                if whole.is_empty() {
                    return None;
                }
                continue;
            };
            let name = name.as_str().to_ascii_lowercase();
            let closing = found.get(1).is_some_and(|slash| !slash.is_empty());
            // An unquoted value may end with a slash, as in `<style data-base=/assets/>`.
            let closes_itself = whole.as_str().ends_with("/>")
                && ATTRIBUTE.replace_all(whole.as_str(), "").ends_with("/>");
            let opens = !closing && !closes_itself;
            let mut code = None;
            if opens && name == "plaintext" {
                self.from = self.html.len();
            } else if opens && (CODE.contains(&name.as_str()) || TEXT.contains(&name.as_str())) {
                self.from = end_of(self.html, whole.end(), &name);
                if CODE.contains(&name.as_str()) {
                    code = Some(whole.end()..self.from);
                }
            }
            return Some(Tag {
                name,
                closing,
                at: whole.range(),
                code,
            });
        }
    }
}

/// The value of an attribute with its character references read.
pub(super) fn decoded(value: &str) -> Cow<'_, str> {
    REFERENCE.replace_all(value, |found: &Captures<'_>| {
        if let Some(name) = found.get(1) {
            return match name.as_str().to_ascii_lowercase().as_str() {
                "amp" => "&",
                "lt" => "<",
                "gt" => ">",
                "quot" => "\"",
                "apos" => "'",
                "nbsp" => "\u{a0}",
                "sol" => "/",
                "bsol" => "\\",
                "colon" => ":",
                _ => ".",
            }
            .to_owned();
        }
        let number = match (found.get(2), found.get(3)) {
            (Some(decimal), _) => decimal.as_str().parse().ok(),
            (_, Some(hex)) => u32::from_str_radix(hex.as_str(), 16).ok(),
            _ => None,
        };
        number
            .filter(|number| *number != 0)
            .and_then(char::from_u32)
            .unwrap_or('\u{fffd}')
            .to_string()
    })
}
