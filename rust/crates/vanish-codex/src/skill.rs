//! Skill mentions. The composers accept any currency sign (`€review`), Codex only `$review`.

/// `\p{Sc}`, the Unicode currency symbols.
fn is_currency(c: char) -> bool {
    matches!(c,
        '$' | '¢'..='¥' | '֏' | '؋' | '߾' | '߿' | '৲' | '৳' | '৻' | '૱' | '௹' | '฿' | '៛'
        | '\u{20a0}'..='\u{20c0}' | '꠸' | '﷼' | '﹩' | '＄' | '￠' | '￡' | '￥' | '￦'
        | '\u{11fdd}'..='\u{11fe0}' | '\u{1e2ff}' | '\u{1ecb0}')
}

/// Punctuation of scripts written without spaces around it, such as CJK full stops.
fn is_script_punctuation(c: char) -> bool {
    matches!(c, '،' | '؛' | '؟' | '۔')
        || (matches!(c, '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}')
            && !c.is_alphanumeric()
            && !c.is_whitespace())
}

fn is_name(c: Option<&char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

fn is_boundary(c: Option<&char>) -> bool {
    c.is_none_or(|&c| c.is_whitespace() || is_script_punctuation(c))
}

/// Whether a name may end before `rest`.
fn ends_here(rest: &[char]) -> bool {
    let punctuation = rest
        .iter()
        .take_while(|c| "*~.,;:!?…)]}\"'’”»`".contains(**c))
        .count();
    is_boundary(rest.first()) || (punctuation > 0 && is_boundary(rest.get(punctuation)))
}

/// Every index an amount such as `20k` or `40mn` starting at `from` may end at.
fn amount_ends(chars: &[char], from: usize) -> Vec<usize> {
    if !chars.get(from).is_some_and(char::is_ascii_digit) {
        return Vec::new();
    }
    let digits = |start: usize, extra: fn(&char) -> bool| {
        start
            + chars[start..]
                .iter()
                .take_while(|c| c.is_ascii_digit() || extra(c))
                .count()
    };
    let end = digits(from, |c| *c == '_');
    let mut ends = vec![end];
    match chars.get(end) {
        Some('k' | 'K') => ends.push(end + 1),
        Some('m' | 'M' | 'b' | 'B' | 't' | 'T') => {
            ends.push(end + 1);
            if chars.get(end + 1) == Some(&'n') {
                ends.push(end + 2);
            }
        }
        Some('e' | 'E') if chars.get(end + 1).is_some_and(char::is_ascii_digit) => {
            ends.push(digits(end + 1, |_| false));
        }
        _ => {}
    }
    ends
}

/// `$20`, `$40mn` and `$50-100k` are money, not skills.
fn is_money(chars: &[char], from: usize) -> bool {
    let stops = |end: usize| {
        !is_name(chars.get(end)) && !(chars.get(end) == Some(&':') && is_name(chars.get(end + 1)))
    };
    amount_ends(chars, from).into_iter().any(|end| {
        stops(end)
            || (chars.get(end) == Some(&'-') && amount_ends(chars, end + 1).into_iter().any(stops))
    })
}

/// Whether a skill mention starts with the currency sign at `sign`.
fn is_mention(chars: &[char], sign: usize) -> bool {
    // Bold, italic and strikethrough markers may wrap a mention.
    let before = chars[..sign].iter().rev().find(|c| !matches!(c, '*' | '~'));
    if !is_boundary(before) || is_money(chars, sign + 1) {
        return false;
    }
    let name = &chars[sign + 1..];
    if !name.first().is_some_and(char::is_ascii_alphanumeric) {
        return false;
    }
    let has_letter = name
        .iter()
        .take_while(|c| is_name(Some(c)) || **c == ':')
        .any(char::is_ascii_alphabetic);
    let mut end = 1;
    while is_name(name.get(end)) || (name.get(end) == Some(&':') && is_name(name.get(end + 1))) {
        end += 1;
    }
    has_letter && ends_here(&name[end..])
}

/// Keeps the skills that `is_skill` knows from running: Codex loads one wherever its name follows
/// a `$`, so a word joiner goes between them.
#[must_use]
pub fn quote_skills(text: &str, is_skill: impl Fn(&str) -> bool) -> String {
    let mut quoted = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        quoted.push(c);
        if !is_currency(c) {
            continue;
        }
        let rest = &text[at + c.len_utf8()..];
        let end = rest.find(|c| !(is_name(Some(&c)) || c == ':'));
        let name = rest[..end.unwrap_or(rest.len())].trim_end_matches(':');
        if !name.is_empty() && is_skill(name) {
            quoted.push('\u{2060}');
        }
    }
    quoted
}

/// Rewrites every skill mention in `text` to the `$name` form.
pub(crate) fn mentions(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(index, &c)| {
            if is_currency(c) && is_mention(&chars, index) {
                '$'
            } else {
                c
            }
        })
        .collect()
}
