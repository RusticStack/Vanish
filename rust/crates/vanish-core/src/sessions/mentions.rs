//! Skills that a message names: the composer writes a chosen one as `$name`.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

/// `$name` in prose. The trailing boundary is checked by hand.
#[allow(
    clippy::expect_used,
    reason = "the pattern is a constant; a test compiles it"
)]
static MENTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:^|\s|[\p{P}\p{S}&&[\x{3000}-\x{303F}\x{FF00}-\x{FFEF}،؛؟۔]])[*~]*(\p{Sc}([a-zA-Z0-9][a-zA-Z0-9_-]*(?::[a-zA-Z0-9_-]+)*))",
    )
    .expect("constant pattern")
});

fn ends_here(rest: &str) -> bool {
    let rest = rest.trim_start_matches([
        '*', '~', '.', ',', ';', ':', '!', '?', '…', ')', ']', '}', '"', '\'', '’', '”', '»', '`',
    ]);
    rest.chars().next().is_none_or(|c| {
        c.is_whitespace() || matches!(c, '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}' | '،' | '؛' | '؟' | '۔')
    })
}

/// The places and names of what may be skills. Prices and variables look the same: only the names
/// of known skills count.
pub(super) fn mentions(text: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
    MENTION.captures_iter(text).filter_map(|found| {
        let (token, name) = (found.get(1)?, found.get(2)?);
        ends_here(&text[token.end()..]).then(|| (token.range(), name.as_str()))
    })
}
