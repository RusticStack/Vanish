//! What the user takes out of a text of the chat: a copy with its form, a quote, a reply.

use nsh_core::prelude::*;
use serde_json::json;
use vanish_client::chat::{Mentions, Passage, Selected, Shown, quote_link, reported};
use vanish_client::contracts::AssistantCitation;
use vanish_client::{ChatSnapshot, ServerSnapshot};

use super::links;
use super::rows::{number, shared};

/// A copy for the clipboard.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatCopied {
    /// Markdown.
    pub text: SharedString,
    pub html: SharedString,
}

/// Words of an answer and where they stand in it, as the protocol has them.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatCitation {
    pub version: f64,
    pub environment_id: SharedString,
    pub thread_id: SharedString,
    pub message_id: SharedString,
    pub text: SharedString,
    pub start: f64,
    pub end: f64,
    pub prefix: SharedString,
    pub suffix: SharedString,
}

/// A subagent whose result an answer reports on.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatReported {
    pub thread_id: SharedString,
    pub environment_id: Option<SharedString>,
    pub title: SharedString,
}

/// What a message carries that replies to an answer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatReply {
    pub id: SharedString,
    /// The first words of the answer.
    pub label: SharedString,
    pub item_id: SharedString,
    pub citation: ChatCitation,
    pub subagents: Vec<ChatReported>,
}

/// A text with its chips, read once for what is asked of it.
fn with<T>(
    text: &str,
    names: &Mentions,
    math: bool,
    ask: impl FnOnce(&Shown) -> Option<T>,
) -> Option<T> {
    let (text, chips) = links::with_chips(text, names);
    ask(&Shown::read(&text, &chips, math))
}

fn find(shown: &Shown, selected: &str, near: Option<f64>) -> Option<Selected> {
    shown.find(selected, near.map(|near| near as usize))
}

/// None in code, and for words that the text does not have: they are copied as they are.
pub fn copied(
    text: &str,
    names: &Mentions,
    math: bool,
    selected: &str,
    near: Option<f64>,
) -> Option<ChatCopied> {
    let copied = with(text, names, math, |shown| {
        shown.copied(find(shown, selected, near)?)
    })?;
    Some(ChatCopied {
        text: copied.text.into(),
        html: copied.html.into(),
    })
}

fn citation(
    chat: &ChatSnapshot,
    server: &ServerSnapshot,
    message: &str,
    passage: Passage,
) -> Option<AssistantCitation> {
    let config = server.config.as_ref()?;
    let citation = json!({
        "version": 1,
        "environmentId": config.environment.environment_id,
        "threadId": &*chat.key.thread,
        "messageId": message,
        "text": passage.text,
        "start": passage.start,
        "end": passage.end,
        "prefix": passage.before,
        "suffix": passage.after,
    });
    serde_json::from_value(citation).ok()
}

/// The link of a quote for a prompt.
pub fn quoted(
    (chat, server): (&ChatSnapshot, &ServerSnapshot),
    message: &str,
    (text, names): (&str, &Mentions),
    selected: &str,
    near: Option<f64>,
) -> Option<String> {
    let passage = with(text, names, true, |shown| {
        shown.passage(find(shown, selected, near)?)
    })?;
    Some(quote_link(&citation(chat, server, message, passage)?))
}

pub fn reply(
    (chat, server): (&ChatSnapshot, &ServerSnapshot),
    (message, item): (&str, &str),
    (text, names): (&str, &Mentions),
) -> Option<ChatReply> {
    let passage = with(text, names, true, |shown| shown.opening())?;
    let citation = citation(chat, server, message, passage)?;
    let subagents = chat.data.as_deref().map(|data| {
        let agents = reported(data, &server.chats.threads, item).into_iter();
        let agent = |agent: vanish_client::chat::Reported| ChatReported {
            thread_id: shared(agent.thread.as_str()),
            environment_id: agent.environment.map(|id| shared(id.as_str())),
            title: label(&agent.title).into(),
        };
        agents.map(agent).collect()
    });
    Some(ChatReply {
        id: context_id(message).into(),
        label: label(&citation.text).into(),
        item_id: shared(item),
        subagents: subagents.unwrap_or_default(),
        citation: ChatCitation {
            version: 1.0,
            environment_id: shared(citation.environment_id.as_str()),
            thread_id: shared(citation.thread_id.as_str()),
            message_id: shared(citation.message_id.as_str()),
            text: citation.text.into(),
            start: number(citation.start),
            end: number(citation.end),
            prefix: citation.prefix.into(),
            suffix: citation.suffix.into(),
        },
    })
}

/// Words that may stand in a link: a label of the protocol.
fn label(text: &str) -> String {
    const MOST: usize = 64;
    let mut units = 0;
    let fits = text.chars().take_while(|c| {
        units += c.len_utf16();
        units <= MOST
    });
    let words: String = fits
        .map(|c| {
            if matches!(c, '[' | ']' | '\\') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words: Vec<&str> = words.split_whitespace().collect();
    if words.is_empty() {
        "response".to_owned()
    } else {
        words.join(" ")
    }
}

/// One for each answer, so that a second reply to it is the same one.
fn context_id(message: &str) -> String {
    let id = format!("response_{message}");
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if id.len() <= 128 && id.chars().all(plain) {
        return id;
    }
    let mut slug = String::new();
    for c in id.chars() {
        if plain(c) {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(48);
    // The slug can be the one of another message; the digest is not.
    let digest = |units: &mut dyn Iterator<Item = u16>, seed: u32| {
        units.fold(seed, |hash, unit| {
            (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193)
        })
    };
    let units: Vec<u16> = id.encode_utf16().collect();
    let forward = digest(&mut units.iter().copied(), 0x811c_9dc5);
    let reverse = digest(&mut units.iter().rev().copied(), 0x9dc5_811c);
    format!("{}-{forward:08x}{reverse:08x}", slug.trim_matches('-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_of_chips_gives_their_source() {
        let names = Mentions::default();
        let text = "Look at [row.rs](src/row.rs:12), **then** at `src/lib.rs`.";
        let selected = "at [row.rs](src/row.rs:12), then";
        let copy = copied(text, &names, true, selected, None).unwrap();
        assert_eq!(&*copy.text, "at [row.rs](src/row.rs:12), **then**");
        assert_eq!(
            &*copy.html,
            "<meta charset=\"utf-8\">at row.rs, <strong>then</strong>"
        );
        assert_eq!(copied(text, &names, true, "never there", None), None);
    }

    #[test]
    fn the_id_of_a_reply_is_safe_and_its_label_short() {
        assert_eq!(context_id("msg_1-a"), "response_msg_1-a");
        let long = context_id("message:turn/1");
        assert_eq!(long, context_id("message:turn/1"));
        assert_ne!(long, context_id("message:turn:1"));
        assert!(long.starts_with("response_message-turn-1-"));
        assert_eq!(long.len(), "response_message-turn-1-".len() + 16);
        assert_eq!(label("See [this]\n\\ now"), "See this now");
        assert_eq!(label(&"abc ".repeat(40)).len(), 63);
        assert_eq!(label("[]"), "response");
    }
}
