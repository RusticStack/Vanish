//! Quotes of an answer: where the words stand in it, so that others find them again.

use std::fmt::Write as _;

use url::form_urlencoded;
use vanish_contracts::AssistantCitation;

use super::shown::{Selected, Shown};

const PROTOCOL: &str = "vanish-citation://v1/";
/// Of the words around a quote, in UTF-16 units.
const AROUND: usize = 32;
/// Longer quotes are refused by the server.
const LONGEST: usize = 8_000;
/// How much of an answer a reply names: enough to know it again.
const OPENING: usize = 300;

/// Words of an answer. Places count UTF-16 units of its text with every run of blanks as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage {
    pub text: String,
    pub start: u64,
    pub end: u64,
    pub before: String,
    pub after: String,
}

impl Shown<'_> {
    /// The words of a selection. None when it has none, or too many.
    #[must_use]
    pub fn passage(&self, selected: Selected) -> Option<Passage> {
        let words = self.words_of(selected)?;
        passage(self.text(), words.start, words.end)
    }

    /// The beginning of the text. An answer of pictures alone gives its source.
    #[must_use]
    pub fn opening(&self) -> Option<Passage> {
        let text = Some(self.text()).filter(|text| !text.trim().is_empty());
        let text = text.unwrap_or(self.source);
        let from = text.len() - text.trim_start().len();
        let trimmed = text.trim();
        let end = units(trimmed.chars(), OPENING);
        passage(text, from, from + end)
    }
}

fn passage(text: &str, from: usize, to: usize) -> Option<Passage> {
    let words = &text[from..to];
    if words.trim().is_empty() || length(words) > LONGEST {
        return None;
    }
    let before = folded(&text[..from]);
    let start = length(&before);
    let end = length(&folded(&text[..to]));
    let around = units(before.chars().rev(), AROUND);
    // Only the next words: an answer can be long.
    let rest = folded(&text[to..]);
    Some(Passage {
        text: words.to_owned(),
        start: start as u64,
        end: end as u64,
        before: before[before.len() - around..].to_owned(),
        after: rest[..units(rest.chars(), AROUND)].to_owned(),
    })
}

fn length(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The bytes of the first characters that take no more than `most` UTF-16 units.
fn units(chars: impl Iterator<Item = char>, most: usize) -> usize {
    let mut taken = 0;
    let fit = chars.take_while(|c| {
        taken += c.len_utf16();
        taken <= most
    });
    fit.map(char::len_utf8).sum()
}

/// Each run of blanks as one space.
fn folded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for c in text.chars() {
        let is_blank = c.is_whitespace() || c == '\u{feff}';
        if !is_blank {
            out.push(c);
        } else if !blank {
            out.push(' ');
        }
        blank = is_blank;
    }
    out
}

/// The link of a quote as a prompt has it.
#[must_use]
pub fn quote_link(citation: &AssistantCitation) -> String {
    let mut link = format!("[Assistant quote]({PROTOCOL}");
    let ids = [
        citation.environment_id.as_str(),
        citation.thread_id.as_str(),
        citation.message_id.as_str(),
    ];
    for (at, id) in ids.into_iter().enumerate() {
        if at > 0 {
            link.push('/');
        }
        for byte in id.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                link.push(char::from(byte));
            } else {
                let _ = write!(link, "%{byte:02X}");
            }
        }
    }
    link.push('?');
    let mut fields = form_urlencoded::Serializer::new(String::new());
    fields
        .append_pair("text", &citation.text)
        .append_pair("start", &citation.start.to_string())
        .append_pair("end", &citation.end.to_string())
        .append_pair("prefix", &citation.prefix)
        .append_pair("suffix", &citation.suffix);
    if let Some(comment) = &citation.comment {
        fields.append_pair("comment", comment);
    }
    link.push_str(&fields.finish());
    link.push(')');
    link
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "# Plan\n\nThe **quick**  brown fox 🦊 jumps\nover (it).\n\n- one\n- two";

    fn cite(selected: &str) -> Passage {
        let shown = Shown::read(ANSWER, &[], true);
        shown.passage(shown.find(selected, None).unwrap()).unwrap()
    }

    #[test]
    fn places_count_as_the_web_app_counts_them() {
        // "Plan The quick brown fox 🦊 jumps over (it). one two"
        let quote = cite("fox 🦊 jumps\nover");
        assert_eq!(quote.text, "fox 🦊 jumps\nover");
        assert_eq!((quote.start, quote.end), (21, 38));
        assert_eq!(quote.before, "Plan The quick brown ");
        assert_eq!(quote.after, " (it). one two");
        // The mark of an item is not of its words.
        assert_eq!(cite("• two").text, "two");
        assert_eq!(cite("one\n• two").text, "one\ntwo");
    }

    #[test]
    fn what_stands_around_a_quote_is_short_and_whole() {
        let answer = format!("{}x{}", "🦊".repeat(40), "🦊".repeat(40));
        let shown = Shown::read(&answer, &[], true);
        let quote = shown.passage(shown.find("x", None).unwrap()).unwrap();
        assert_eq!((quote.start, quote.end), (80, 81));
        assert_eq!(quote.before, "🦊".repeat(16));
        assert_eq!(quote.after, "🦊".repeat(16));
    }

    #[test]
    fn a_reply_names_the_beginning() {
        let long = "word ".repeat(200);
        let opening = Shown::read(&long, &[], true).opening().unwrap();
        assert_eq!((opening.start, opening.end), (0, 300));
        assert_eq!(opening.text.len(), 300);
        let picture = Shown::read("![](shot.png)", &[], true).opening().unwrap();
        assert_eq!(picture.text, "![](shot.png)");
        assert_eq!(Shown::read(" \n", &[], true).opening(), None);
    }

    #[test]
    fn the_link_is_the_one_of_the_web_app() {
        let citation: AssistantCitation = serde_json::from_value(serde_json::json!({
            "version": 1,
            "environmentId": "env (1)",
            "threadId": "t/1",
            "messageId": "m",
            "text": "a & b\n*c*",
            "start": 4,
            "end": 13,
            "prefix": "",
            "suffix": "ü~",
        }))
        .unwrap();
        assert_eq!(
            quote_link(&citation),
            "[Assistant quote](vanish-citation://v1/env%20%281%29/t%2F1/m?text=a+%26+b%0A*c*&start=4&end=13&prefix=&suffix=%C3%BC%7E)"
        );
    }
}
