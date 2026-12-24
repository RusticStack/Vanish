//! Links to a chat, as an agent writes them in a message and pastes them into a call.

use vanish_contracts::{EnvironmentId, ThreadId};

use crate::ids::encoded;

const PREFIX: &str = "vanish-thread://v2/";

/// Characters that would end the link or its brackets.
fn is_unsafe(c: char) -> bool {
    c.is_whitespace() || c.is_control() || "<>()[]\\\"`".contains(c)
}

/// A Markdown link to the chat.
#[must_use]
pub fn thread_link(environment: &EnvironmentId, thread: &ThreadId, title: &str) -> String {
    let part = |text: &str| {
        if text.contains(is_unsafe) || text.contains('/') {
            // Round brackets are kept by URLs and would end the Markdown link.
            encoded(text).replace('(', "%28").replace(')', "%29")
        } else {
            text.to_owned()
        }
    };
    let href = format!(
        "{PREFIX}{}/{}",
        part(environment.as_str()),
        part(thread.as_str())
    );
    let label = escaped(title);
    if label.is_empty() {
        format!("<{href}>")
    } else {
        format!("[{label}]({href})")
    }
}

fn escaped(title: &str) -> String {
    let words: Vec<&str> = title.split_whitespace().collect();
    let mut out = String::with_capacity(title.len());
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        // A backslash in a Windows path would escape what follows it.
        let mut letters = word.chars();
        let path =
            letters.next().is_some_and(|c| c.is_ascii_alphabetic()) && letters.next() == Some(':');
        for c in word.chars() {
            if "[]\\*_`~<&|$".contains(c) {
                if path {
                    out.push_str(&format!("&#{};", u32::from(c)));
                    continue;
                }
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

/// The chat ids of this computer that a pasted text links to.
#[must_use]
pub fn linked_threads(text: &str, environment: &EnvironmentId) -> Vec<ThreadId> {
    text.split(PREFIX)
        .skip(1)
        .filter_map(|rest| {
            let link: &str = rest.split(is_unsafe).next()?;
            let (of, thread) = link.split_once('/')?;
            (decoded(of)? == environment.as_str())
                .then(|| decoded(thread).and_then(|id| ThreadId::new(id).ok()))
                .flatten()
        })
        .collect()
}

#[must_use]
pub fn has_links(text: &str) -> bool {
    text.contains("vanish-thread://v")
}

fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let digit = |byte: u8| char::from(byte).to_digit(16);
            let value = digit(rest.next()?)? * 16 + digit(rest.next()?)?;
            bytes.push(u8::try_from(value).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_its_chat_again() {
        let environment = EnvironmentId::new("home").unwrap();
        let thread = ThreadId::new("thread:delegated-task:a%3Ab (1)").unwrap();
        let link = thread_link(&environment, &thread, "Fix *the* parser [x]");
        assert!(link.starts_with(r"[Fix \*the\* parser \[x\]](vanish-thread://v2/home/"));
        assert_eq!(linked_threads(&link, &environment), [thread]);
        let other = EnvironmentId::new("work").unwrap();
        assert!(linked_threads(&link, &other).is_empty());
    }
}
