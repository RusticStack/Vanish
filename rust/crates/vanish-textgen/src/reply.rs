//! Makes what a model answered fit where it goes.

use serde::Deserialize;
use vanish_git::text::{grapheme_prefix, is_js_space, js_trim, js_trim_end, utf16_len};

const MAX_TITLE: usize = 120;
const MAX_SUBJECT: usize = 72;

fn first_line(text: &str) -> &str {
    let line = js_trim(text).split('\n').next().unwrap_or_default();
    js_trim(line)
}

pub(crate) fn commit_subject(answer: &str) -> String {
    let subject = js_trim(first_line(answer).trim_end_matches('.'));
    let subject = js_trim_end(grapheme_prefix(subject, MAX_SUBJECT));
    if subject.is_empty() {
        "Update project files".to_owned()
    } else {
        subject.to_owned()
    }
}

fn unquoted(text: &str) -> &str {
    let mut inner = text.chars();
    match (inner.next(), inner.next_back()) {
        (Some(open @ ('\'' | '"' | '`')), Some(close))
            if open == close && !inner.as_str().contains(open) =>
        {
            inner.as_str()
        }
        _ => text,
    }
}

/// The title in one line, or `New thread` when the model gave none.
pub(crate) fn thread_title(answer: &str) -> String {
    #[derive(Deserialize)]
    struct Titled {
        title: String,
    }
    // Before the title is cut, which could take the closing brace.
    let titled = serde_json::from_str::<Titled>(answer);
    let title = titled.as_ref().map_or(answer, |titled| &titled.title);
    let words: Vec<&str> = unquoted(first_line(title))
        .split(is_js_space)
        .filter(|word| !word.is_empty())
        .collect();
    let title = words.join(" ");
    if title.is_empty() {
        "New thread".to_owned()
    } else if utf16_len(&title) <= MAX_TITLE {
        title
    } else {
        format!("{}...", js_trim_end(grapheme_prefix(&title, MAX_TITLE - 3)))
    }
}
