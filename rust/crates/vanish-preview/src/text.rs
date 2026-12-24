//! Cuts and cleans what pages say. Lengths are UTF-16 units, as clients count.

use std::sync::LazyLock;

use regex::Regex;
use unicode_segmentation::UnicodeSegmentation;

use crate::page::TITLE_LIMIT;

/// Longer addresses are cut where they are told.
const URL_LIMIT: usize = 2048;

/// At most `units` of a text, never half a character.
pub(crate) fn prefix(text: &str, units: usize) -> &str {
    let mut left = units;
    for (at, character) in text.char_indices() {
        match left.checked_sub(character.len_utf16()) {
            Some(rest) => left = rest,
            None => return text.get(..at).unwrap_or(text),
        }
    }
    text
}

/// A page's title as clients get it; a flag at the cut goes whole.
pub(crate) fn title(text: &str) -> &str {
    let is_half = |character: &char| matches!(character, '\u{1F1E6}'..='\u{1F1FF}');
    let cut = prefix(text, TITLE_LIMIT);
    let halves = cut.chars().rev().take_while(is_half).count();
    let next = text.get(cut.len()..).and_then(|rest| rest.chars().next());
    if halves % 2 == 1 && next.is_some_and(|next| is_half(&next)) {
        let end = cut.char_indices().next_back().map_or(0, |(at, _)| at);
        return cut.get(..end).unwrap_or(cut);
    }
    cut
}

/// The first characters as a reader counts them.
pub(crate) fn graphemes(text: &str, count: usize) -> &str {
    match text.grapheme_indices(true).nth(count) {
        Some((at, _)) => text.get(..at).unwrap_or(text),
        None => text,
    }
}

pub(crate) fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or(text)
}

/// Undoes the escapes of a quoted YAML value; one that is no tab or line break becomes a character
/// that starts no scheme.
fn unescaped(text: &str) -> impl Iterator<Item = char> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let character = rest.chars().next()?;
        rest = rest.get(character.len_utf8()..).unwrap_or_default();
        if character != '\\' {
            return Some(character);
        }
        let Some(code) = rest.chars().next().filter(|code| *code != '\n') else {
            return Some(character);
        };
        let digits = match code {
            'x' | 'X' => 2,
            'u' | 'U' => 4,
            _ => 0,
        };
        let number = (digits > 0)
            .then(|| rest.get(1..=digits))
            .flatten()
            .filter(|number| number.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|number| u32::from_str_radix(number, 16).ok());
        if let Some(number) = number {
            rest = rest.get(1 + digits..).unwrap_or_default();
            return Some(char::from_u32(number).unwrap_or('\u{1}'));
        }
        rest = rest.get(code.len_utf8()..).unwrap_or_default();
        Some(match code {
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            '"' | '\\' => code,
            _ => '\u{1}',
        })
    })
}

/// The part of a `data:` address before its first comma or semicolon, read as a browser would: it
/// overlooks leading blanks, and line breaks everywhere.
fn media_type(url: &str) -> Option<String> {
    let url = url.strip_prefix(['"', '\'']).unwrap_or(url);
    let mut characters = unescaped(url)
        .filter(|character| !matches!(character, '\t' | '\n' | '\r'))
        .skip_while(|character| *character <= ' ');
    for expected in "data:".chars() {
        if characters.next()?.to_ascii_lowercase() != expected {
            return None;
        }
    }
    // Two parts of 64 and a slash is the longest that is kept.
    Some(
        characters
            .take_while(|character| !matches!(character, ',' | ';'))
            .take(256)
            .collect(),
    )
}

/// A `data:` address carries its content, which can be a whole file. Only its type stays.
pub(crate) fn without_data(url: &str) -> std::borrow::Cow<'_, str> {
    let Some(kind) = media_type(url) else {
        return url.into();
    };
    let kind = kind.trim();
    let part = |part: &str| {
        (1..=64).contains(&part.len())
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
    };
    let kind = match kind.split_once('/') {
        Some((first, second)) if part(first) && part(second) => kind,
        _ => "",
    };
    format!("data:{kind},…").into()
}

/// An address as clients get it.
pub(crate) fn address(url: &str) -> String {
    prefix(&without_data(url), URL_LIMIT).to_owned()
}

/// The browser's own messages quote `data:` addresses whole. What a page logs is its own text and
/// stays.
pub(crate) fn console(text: String, by_page: bool) -> String {
    #[allow(clippy::unwrap_used)]
    static DATA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)(^|[^a-z\d])(data:[^,;]*[,;].*)").unwrap());
    let text = if by_page {
        text
    } else {
        match DATA.captures(&text).and_then(|found| found.get(2)) {
            Some(data) => format!(
                "{}{}",
                text.get(..data.start()).unwrap_or_default(),
                without_data(data.as_str())
            ),
            None => text,
        }
    };
    if text.len() <= 2_000 {
        return text;
    }
    prefix(&text, 2_000).to_owned()
}

/// Whether an address names a program instead of a page, such as `mailto:`.
pub(crate) fn is_app_link(url: &str) -> bool {
    const BROWSER: [&str; 11] = [
        "about",
        "blob",
        "chrome",
        "data",
        "devtools",
        "file",
        "filesystem",
        "http",
        "https",
        "javascript",
        "view-source",
    ];
    url::Url::parse(url).is_ok_and(|url| !BROWSER.contains(&url.scheme()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_never_split_a_character_or_a_flag() {
        assert_eq!(prefix("a😀b", 2), "a");
        assert_eq!(prefix("a😀b", 3), "a😀");
        let flags = "🇳🇱".repeat(200);
        assert_eq!(title(&flags), "🇳🇱".repeat(128));
        assert_eq!(
            title(&format!("a{flags}")),
            format!("a{}", "🇳🇱".repeat(127))
        );
        assert_eq!(graphemes("👩‍👩‍👧é!", 2), "👩‍👩‍👧é");
    }

    #[test]
    fn the_content_of_data_addresses_goes() {
        for (url, shown) in [
            ("https://example.test/a", "https://example.test/a"),
            ("data:text/html,<b>secret</b>", "data:text/html,…"),
            (" DA\tTA:image/png;base64,AAAA", "data:image/png,…"),
            ("\"\\x64ata:text/plain,secret\"", "data:text/plain,…"),
            ("data:secret words", "data:,…"),
            ("metadata:x", "metadata:x"),
        ] {
            assert_eq!(without_data(url), shown, "{url}");
        }
        let blocked = "Not allowed to navigate top frame to data URL: data:text/html,secret\nmore";
        assert_eq!(
            console(blocked.to_owned(), false),
            "Not allowed to navigate top frame to data URL: data:text/html,…"
        );
        assert_eq!(console(blocked.to_owned(), true), blocked);
    }

    #[test]
    fn app_links_are_told_from_pages() {
        assert!(is_app_link("mailto:someone@example.test"));
        assert!(is_app_link("obsidian://open"));
        assert!(!is_app_link("https://example.test/"));
        assert!(!is_app_link("about:blank"));
        assert!(!is_app_link("not an address"));
    }
}
