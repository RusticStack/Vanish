//! Frame parts: long server messages travel as several WebSocket messages, so that a slow link
//! still shows the client signs of life.

use std::borrow::Cow;

/// The largest message the server sends. At 4,000 bytes/s one takes about 12 seconds, inside
/// the client's 15 second liveness timeout.
pub const PART_BYTES: usize = 48 * 1024;

/// No JSON message starts with a record separator. It marks every part but the last.
const PREFIX: char = '\u{1e}';

/// The parts `frame` is sent as: `(prefix, body)` pairs whose concatenation is at most
/// [`PART_BYTES`], never cutting a character.
pub(crate) fn split_parts(frame: &str) -> impl Iterator<Item = (&str, &str)> {
    const PAYLOAD: usize = PART_BYTES - PREFIX.len_utf8();
    const MARK: &str = "\u{1e}";
    let mut rest = Some(frame);
    std::iter::from_fn(move || {
        let text = rest?;
        if text.len() <= PAYLOAD {
            rest = None;
            return Some(("", text));
        }
        let (head, tail) = text.split_at(text.floor_char_boundary(PAYLOAD));
        rest = Some(tail);
        Some((MARK, head))
    })
}

/// The messages `frame` is sent as: parts of at most [`PART_BYTES`], never cutting a character.
pub fn split(frame: &str) -> impl Iterator<Item = Cow<'_, str>> {
    split_parts(frame).map(|(prefix, head)| {
        if prefix.is_empty() {
            Cow::Borrowed(head)
        } else {
            let mut part = String::with_capacity(prefix.len() + head.len());
            part.push_str(prefix);
            part.push_str(head);
            Cow::Owned(part)
        }
    })
}

/// Joins parts back into whole frames.
#[derive(Debug)]
pub(crate) struct Joiner {
    pending: String,
    limit: usize,
}

impl Joiner {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            pending: String::new(),
            limit,
        }
    }

    /// The whole frame once its last part arrived. `Err` when the frame outgrows the limit.
    pub(crate) fn push(&mut self, message: String) -> Result<Option<String>, FrameTooLong> {
        let part = message.strip_prefix(PREFIX);
        if part.is_none() && self.pending.is_empty() {
            return Ok(Some(message));
        }
        let text = part.unwrap_or(&message);
        if self.pending.len() + text.len() > self.limit {
            self.pending = String::new();
            return Err(FrameTooLong);
        }
        self.pending.push_str(text);
        Ok(part.is_none().then(|| std::mem::take(&mut self.pending)))
    }
}

#[derive(Debug)]
pub(crate) struct FrameTooLong;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_parts_of_any_size() {
        let mut joiner = Joiner::new(1024);
        let messages = ["\u{1e}ab", "\u{1e}cdef", "g", "whole"];
        let joined: Vec<_> = messages
            .into_iter()
            .map(|message| joiner.push(message.to_owned()).unwrap())
            .collect();
        assert_eq!(
            joined,
            [None, None, Some("abcdefg".into()), Some("whole".into())]
        );
    }

    #[test]
    fn refuses_an_endless_frame() {
        let mut joiner = Joiner::new(4);
        assert!(joiner.push("\u{1e}abcd".to_owned()).is_ok());
        assert!(joiner.push("\u{1e}e".to_owned()).is_err());
        assert_eq!(joiner.push("ok".to_owned()).unwrap().unwrap(), "ok");
    }
}
