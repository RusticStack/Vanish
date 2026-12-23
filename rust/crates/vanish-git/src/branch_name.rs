//! Branch names made from a commit subject.

use std::collections::BTreeSet;

use unicode_normalization::UnicodeNormalization;

use crate::text::js_trim;

const MAX_LENGTH: usize = 64;

/// Latin letters NFKD leaves whole or splits with a spacing mark.
fn latin_fold(letter: char) -> Option<&'static str> {
    Some(match letter {
        'Ŀ' => "L",
        'ŀ' => "l",
        'ŉ' => "n",
        'Đ' | 'Ð' => "D",
        'đ' | 'ð' => "d",
        'ß' => "ss",
        'ẞ' => "SS",
        'Ł' => "L",
        'ł' => "l",
        'Ø' => "O",
        'ø' => "o",
        'Æ' => "AE",
        'æ' => "ae",
        'Œ' => "OE",
        'œ' => "oe",
        'Þ' => "TH",
        'þ' => "th",
        'Ħ' => "H",
        'ħ' => "h",
        'ı' => "i",
        'ĸ' => "q",
        'Ŋ' => "N",
        'ŋ' => "n",
        'Ŧ' => "T",
        'ŧ' => "t",
        _ => return None,
    })
}

fn fold_latin(text: &str) -> String {
    if text.is_ascii() {
        return text.to_owned();
    }
    let mut folded = String::with_capacity(text.len());
    for letter in text.chars() {
        match latin_fold(letter) {
            Some(ascii) => folded.push_str(ascii),
            None => folded.push(letter),
        }
    }
    folded
        .nfkd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect()
}

fn fragment(raw: &str) -> String {
    let lowered = js_trim(&fold_latin(raw)).to_lowercase();
    let mut name = String::with_capacity(lowered.len());
    for c in lowered.chars().filter(|c| !matches!(c, '\'' | '"' | '`')) {
        let c = match c {
            'a'..='z' | '0'..='9' | '/' | '_' => c,
            _ => '-',
        };
        if !(matches!(c, '/' | '-') && name.ends_with(c)) {
            name.push(c);
        }
    }
    let separator = |c| matches!(c, '/' | '_' | '-');
    let mut name = name.trim_matches(separator).to_owned();
    // Only ASCII is left.
    name.truncate(MAX_LENGTH);
    name.truncate(name.trim_end_matches(separator).len());
    if name.is_empty() {
        "update".to_owned()
    } else {
        name
    }
}

/// The name under `feature/`, unless the text already names a folder.
#[must_use]
pub fn feature_branch_name(raw: &str) -> String {
    let name = fragment(raw);
    if name.contains('/') {
        name
    } else {
        format!("feature/{name}")
    }
}

/// [`feature_branch_name`] with a number on each part that would collide with an existing branch.
#[must_use]
pub fn unused_feature_branch_name<'a>(
    existing: impl IntoIterator<Item = &'a str>,
    preferred: &str,
) -> String {
    let preferred = js_trim(preferred);
    let base = feature_branch_name(if preferred.is_empty() {
        "feature/update"
    } else {
        preferred
    });
    let existing: BTreeSet<String> = existing.into_iter().map(str::to_lowercase).collect();
    let mut resolved = String::new();
    let mut parts = base.split('/').peekable();
    while let Some(part) = parts.next() {
        let is_leaf = parts.peek().is_none();
        let base = if resolved.is_empty() {
            part.to_owned()
        } else {
            format!("{resolved}/{part}")
        };
        // A leaf cannot take the name of a folder that holds other branches.
        let taken = |candidate: &str| {
            let folder = format!("{candidate}/");
            existing.contains(candidate)
                || is_leaf
                    && existing
                        .range(folder.clone()..)
                        .next()
                        .is_some_and(|next| next.starts_with(&folder))
        };
        let mut candidate = base.clone();
        let mut suffix = 2_u32;
        while taken(&candidate) {
            candidate = format!("{base}-{suffix}");
            suffix += 1;
        }
        resolved = candidate;
    }
    resolved
}
