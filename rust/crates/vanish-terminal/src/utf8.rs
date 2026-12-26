//! Incremental UTF-8 decoding: a character split across two reads stays whole, and bytes that
//! are not UTF-8 become U+FFFD.

use std::borrow::Cow;

#[derive(Debug, Default)]
pub(crate) struct Utf8Decoder {
    tail: Vec<u8>,
}

impl Utf8Decoder {
    pub(crate) fn decode<'a>(&mut self, bytes: &'a [u8]) -> Cow<'a, str> {
        if self.tail.is_empty()
            && let Ok(text) = std::str::from_utf8(bytes)
        {
            return Cow::Borrowed(text);
        }
        let mut input = std::mem::take(&mut self.tail);
        input.extend_from_slice(bytes);
        let mut rest = input.as_slice();
        let mut out = String::with_capacity(rest.len());
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    out.push_str(text);
                    break;
                }
                Err(error) => {
                    let (valid, after) = rest.split_at(error.valid_up_to());
                    if let Ok(text) = std::str::from_utf8(valid) {
                        out.push_str(text);
                    }
                    let Some(bad) = error.error_len() else {
                        self.tail = after.to_vec();
                        break;
                    };
                    out.push('\u{fffd}');
                    rest = &after[bad..];
                }
            }
        }
        Cow::Owned(out)
    }

    /// What is left when the input ends inside a character.
    pub(crate) fn finish(&mut self) -> &'static str {
        if std::mem::take(&mut self.tail).is_empty() {
            ""
        } else {
            "\u{fffd}"
        }
    }
}
