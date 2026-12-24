//! Text of an answer that a message quotes.

use nsh_core::prelude::*;
use vanish_client::contracts::AssistantCitation;

use super::links::decoded;
use super::rows::shared;

/// The protocol's address of a quote: `environment/thread/message?text=…` follows.
pub const QUOTE: &str = "vanish-citation://v1/";

/// A quoted text and where it stands.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatQuote {
    /// Another server than the chat's.
    pub server: Option<SharedString>,
    pub thread: SharedString,
    pub message: SharedString,
    pub text: SharedString,
    /// What stands around it.
    pub before: SharedString,
    pub after: SharedString,
    pub comment: Option<SharedString>,
}

type ServerOf<'a> = &'a dyn Fn(&str) -> Option<SharedString>;

pub fn from_record(quote: &AssistantCitation, server_of: ServerOf) -> ChatQuote {
    let comment = quote.comment.as_deref().map_or("", str::trim);
    ChatQuote {
        server: server_of(quote.environment_id.as_str()),
        thread: shared(quote.thread_id.as_str()),
        message: shared(quote.message_id.as_str()),
        text: shared(&quote.text),
        before: shared(&quote.prefix),
        after: shared(&quote.suffix),
        comment: (!comment.is_empty()).then(|| shared(comment)),
    }
}

/// Reads the address of a quote.
pub fn from_address(address: &str, server_of: ServerOf) -> Option<ChatQuote> {
    let (path, query) = address.strip_prefix(QUOTE)?.split_once('?')?;
    let mut parts = path.split('/').map(decoded);
    let (environment, thread, message) = (parts.next()?, parts.next()?, parts.next()?);
    let field = |name: &str| {
        let mut fields = query.split('&').filter_map(|field| field.split_once('='));
        let (_, value) = fields.find(|(key, _)| *key == name)?;
        Some(decoded(&value.replace('+', " ")))
    };
    let text = field("text").filter(|text| !text.is_empty())?;
    let whole = parts.next().is_none() && !thread.is_empty() && !message.is_empty();
    whole.then(|| ChatQuote {
        server: server_of(&environment),
        thread: shared(thread),
        message: shared(message),
        text: shared(text),
        before: shared(field("prefix").unwrap_or_default()),
        after: shared(field("suffix").unwrap_or_default()),
        comment: field("comment")
            .filter(|comment| !comment.trim().is_empty())
            .map(|comment| shared(comment.trim())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_of_a_quote_is_read() {
        let address = "vanish-citation://v1/env%201/t/m?text=two+words%2C+100%25&start=4&end=9&prefix=a&suffix=&comment=+why%3F";
        let quote = from_address(address, &|environment| Some(shared(environment))).unwrap();
        assert_eq!(quote.server.as_deref(), Some("env 1"));
        assert_eq!((&*quote.thread, &*quote.message), ("t", "m"));
        assert_eq!(&*quote.text, "two words, 100%");
        assert_eq!((&*quote.before, &*quote.after), ("a", ""));
        assert_eq!(quote.comment.as_deref(), Some("why?"));
        assert_eq!(
            from_address("vanish-citation://v1/e/t?text=a", &|_| None),
            None
        );
    }
}
