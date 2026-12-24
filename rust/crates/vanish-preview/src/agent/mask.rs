//! Hides what a page shows as dots: passwords in its texts and in its accessibility tree.

use std::sync::LazyLock;

use aho_corasick::AhoCorasick;
use regex::Regex;

use crate::text::without_data;

const MASK: &str = "••••••••";
/// All forms of all hidden values together.
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// The values to hide, in every form they can be written in.
pub(super) struct Dotted {
    forms: AhoCorasick,
    /// Whether a form is so short that it is only hidden as a word of its own.
    words: Vec<bool>,
}

/// More is hidden than can be looked for.
#[derive(Debug)]
pub(super) struct TooLong;

fn is_word(letter: Option<char>) -> bool {
    letter.is_some_and(|letter| letter.is_alphanumeric() || letter == '_')
}

/// As Playwright writes a text in quotes: like JSON, but `\xNN` for a control character without a
/// name.
fn quoted(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len());
    for letter in value.chars() {
        match letter {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\u{8}' => quoted.push_str("\\b"),
            '\u{c}' => quoted.push_str("\\f"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            letter if letter.is_control() => {
                quoted.push_str(&format!("\\x{:02x}", u32::from(letter)));
            }
            letter => quoted.push(letter),
        }
    }
    quoted
}

impl Dotted {
    /// Nothing when there is nothing to hide.
    pub(super) fn new<'a>(values: impl Iterator<Item = &'a str>) -> Result<Option<Self>, TooLong> {
        let mut forms: Vec<(String, bool)> = Vec::new();
        let mut bytes = 0;
        for value in values {
            let json = serde_json::to_string(value).map_err(|_| TooLong)?;
            let json = json
                .get(1..json.len().saturating_sub(1))
                .unwrap_or_default()
                .to_owned();
            // Short values are words only, so that other text stays readable.
            let word = value.encode_utf16().count() < 4;
            for form in [value.to_owned(), json, quoted(value)] {
                for form in [form.replace('\'', "''"), form] {
                    if !form.is_empty() && !forms.iter().any(|(known, _)| *known == form) {
                        bytes += form.len();
                        forms.push((form, word));
                    }
                }
            }
            if bytes > MAX_BYTES {
                return Err(TooLong);
            }
        }
        if forms.is_empty() {
            return Ok(None);
        }
        let words = forms.iter().map(|(_, word)| *word).collect();
        let forms = AhoCorasick::new(forms.iter().map(|(form, _)| form)).map_err(|_| TooLong)?;
        Ok(Some(Self { forms, words }))
    }

    /// Where values stand in a text: from the left, the longest first.
    fn matches(&self, text: &str) -> Vec<(usize, usize)> {
        let mut found: Vec<(usize, usize)> = self
            .forms
            .find_overlapping_iter(text)
            .filter(|found| {
                let word = self.words.get(found.pattern().as_usize()) == Some(&true);
                let before = text
                    .get(..found.start())
                    .and_then(|text| text.chars().next_back());
                let after = text.get(found.end()..).and_then(|text| text.chars().next());
                !word || !is_word(before) && !is_word(after)
            })
            .map(|found| (found.start(), found.end()))
            .collect();
        found.sort_by_key(|(start, end)| (*start, std::cmp::Reverse(*end)));
        let mut last = 0;
        found.retain(|(start, end)| {
            let next = *start >= last;
            if next {
                last = *end;
            }
            next
        });
        found
    }

    fn replace(&self, text: &str, keep: impl Fn(usize, usize) -> bool) -> String {
        let mut masked = String::with_capacity(text.len());
        let mut done = 0;
        for (start, end) in self.matches(text) {
            if keep(start, end) {
                continue;
            }
            masked.push_str(text.get(done..start).unwrap_or_default());
            masked.push_str(MASK);
            done = end;
        }
        masked.push_str(text.get(done..).unwrap_or_default());
        masked
    }

    pub(super) fn mask(&self, text: &str) -> String {
        self.replace(text, |_, _| false)
    }

    /// Hides the values in a tree but keeps its roles and attributes, so that its references work.
    /// A name between slashes stands without quotes and can hold what looks like an attribute, so
    /// only Playwright's own attributes count.
    pub(super) fn mask_tree(&self, tree: &str) -> String {
        #[allow(clippy::unwrap_used)]
        static LINE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
                r#"^(\s*- '?[^\s"':]+)"#,
                r#"( "(?:[^"\\]|\\[^\r\u{2028}\u{2029}])*"| /(?:[^\r\u{2028}\u{2029}]*?/)?)?"#,
                r"((?: \[(?:active|checked(?:=mixed)?|disabled|expanded|level=[0-9]+|pressed(?:=mixed)?",
                r"|selected|ref=(?:f[0-9]+)?e[0-9]+|cursor=pointer|box=-?[0-9]+,-?[0-9]+,[0-9]+,[0-9]+)\])*'?)",
                r"(:[^\r\u{2028}\u{2029}]*)?$",
            ))
            .unwrap()
        });
        let lines: Vec<String> = tree
            .split('\n')
            .map(|line| {
                let node = LINE.captures(line);
                let end_of = |group| {
                    node.as_ref()
                        .and_then(|node| node.get(group))
                        .map(|found| found.end())
                };
                let name = end_of(1).unwrap_or(0);
                let attributes = end_of(2).unwrap_or(name);
                let end = end_of(3).unwrap_or(attributes);
                self.replace(line, |from, to| {
                    to <= name || (from >= attributes && to <= end)
                })
            })
            .collect();
        lines.join("\n")
    }
}

/// Takes the content out of the `data:` addresses in a tree.
pub(super) fn tree_without_data(tree: &str) -> String {
    let lines: Vec<String> = tree
        .split('\n')
        .map(|line| {
            let address = line
                .trim_start()
                .strip_prefix("- /url: ")
                .and_then(|address| line.strip_suffix(address).map(|start| (start, address)));
            match address {
                Some((start, address)) => format!("{start}{}", without_data(address)),
                None => line.to_owned(),
            }
        })
        .collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dotted(values: &[&str]) -> Dotted {
        Dotted::new(values.iter().copied()).unwrap().unwrap()
    }

    #[test]
    fn values_are_hidden_in_all_their_forms() {
        let hidden = dotted(&["it's \"so\" secret\u{1}"]);
        for text in [
            "a it's \"so\" secret\u{1} b",
            r#"a it's \"so\" secret\u0001 b"#,
            r#"a it's \"so\" secret\x01 b"#,
            "a it''s \"so\" secret\u{1} b",
        ] {
            assert_eq!(hidden.mask(text), "a •••••••• b", "{text}");
        }
        assert!(Dotted::new(std::iter::empty()).unwrap().is_none());
    }

    #[test]
    fn short_values_are_hidden_as_words_only() {
        let hidden = dotted(&["abc", "a"]);
        assert_eq!(
            hidden.mask("abc abcd xabc, a an"),
            "•••••••• abcd xabc, •••••••• an"
        );
        let hidden = dotted(&["hunter2", "hunter2000"]);
        assert_eq!(hidden.mask("xhunter2000x hunter2"), "x••••••••x ••••••••");
    }

    #[test]
    fn a_tree_keeps_its_roles_and_references() {
        let hidden = dotted(&["button", "e12"]);
        assert_eq!(
            hidden.mask_tree("- button \"button e12\" [ref=e12] [cursor=pointer]: button"),
            "- button \"•••••••• ••••••••\" [ref=e12] [cursor=pointer]: ••••••••"
        );
        assert_eq!(
            hidden.mask_tree("- text: x [ref=e12]"),
            "- text: x [ref=••••••••]"
        );
    }

    #[test]
    fn data_addresses_in_a_tree_lose_their_content() {
        assert_eq!(
            tree_without_data(
                "- link:\n  - /url: data:text/html,<b>secret</b>\n  - text: data:x,y"
            ),
            "- link:\n  - /url: data:text/html,…\n  - text: data:x,y"
        );
    }
}
