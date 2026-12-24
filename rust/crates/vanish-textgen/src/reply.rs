//! Reads what a model answered: finds the JSON in it and makes the text fit where it goes.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::Deserialize;
use serde_json::Value;
use vanish_git::text::{grapheme_prefix, is_js_space, js_trim, js_trim_end, utf16_len};

const MAX_TITLE: usize = 120;
const MAX_SUBJECT: usize = 72;

/// The index of the brace that closes the one at `start`.
fn object_end(text: &str, start: usize) -> Option<usize> {
    let mut depth = 0_u32;
    let mut in_string = false;
    let mut escaping = false;
    for (index, byte) in text.bytes().enumerate().skip(start) {
        match byte {
            _ if escaping => escaping = false,
            b'\\' if in_string => escaping = true,
            b'"' => in_string = !in_string,
            b'{' if !in_string => depth += 1,
            b'}' if !in_string => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Reads JSON that may have comments and commas before a closing bracket.
fn lenient(text: &str) -> Option<Value> {
    static COMMENTS: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r#"("(?:[^"\\]|\\.)*")|//[^\r\n]*|/\*[\s\S]*?\*/"#).ok());
    static COMMAS: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r#"("(?:[^"\\]|\\.)*")|([\[{]\s*,)|,(\s*[}\]])"#).ok());
    if let Ok(value) = serde_json::from_str(text) {
        return Some(value);
    }
    let bare = COMMENTS
        .as_ref()?
        .replace_all(text, |found: &Captures<'_>| {
            found
                .get(1)
                .map_or(" ", |string| string.as_str())
                .to_owned()
        });
    let bare = COMMAS.as_ref()?.replace_all(&bare, |found: &Captures<'_>| {
        found
            .get(3)
            .unwrap_or(found.get_match())
            .as_str()
            .to_owned()
    });
    serde_json::from_str(&bare).ok()
}

/// The JSON object in an answer that may have prose or a code fence around it.
pub(crate) fn json_object(answer: &str) -> &str {
    let answer = js_trim(answer);
    let Some(first) = answer.find('{') else {
        return answer;
    };
    // Every brace in order: one quoted in prose shifts the string state, so its scan may never
    // end or may end on a brace inside the object.
    let mut unreadable = None;
    let mut empty = None;
    for (start, _) in answer.match_indices('{') {
        let Some(end) = object_end(answer, start) else {
            continue;
        };
        let candidate = &answer[start..=end];
        match lenient(candidate) {
            Some(Value::Object(fields)) if !fields.is_empty() => return candidate,
            Some(_) => {
                empty.get_or_insert(candidate);
            }
            None => {
                unreadable.get_or_insert(candidate);
            }
        }
    }
    empty.or(unreadable).unwrap_or(&answer[first..])
}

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
