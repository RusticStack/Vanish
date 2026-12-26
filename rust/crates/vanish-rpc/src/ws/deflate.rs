//! `permessage-deflate` (RFC 7692), negotiated the way the `ws` package does it for the server
//! and the way browsers offer it for the client. Context takeover stays on unless the peer asks
//! otherwise, so the window is shared across messages and small ones compress well.

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

const NAME: &str = "permessage-deflate";
/// What the client sends in `Sec-WebSocket-Extensions`.
pub(super) const CLIENT_OFFER: &str = "permessage-deflate; client_max_window_bits";
/// The bytes a sync flush ends with, which the wire format leaves out.
const TAIL: [u8; 4] = [0, 0, 0xff, 0xff];

/// The agreed parameters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Params {
    server_no_context_takeover: bool,
    client_no_context_takeover: bool,
    server_max_window_bits: Option<u8>,
    client_max_window_bits: Option<u8>,
}

/// The extension header could not be understood.
#[derive(Debug)]
pub(super) struct BadHeader;

#[derive(Default)]
struct Offer {
    params: Params,
    /// `client_max_window_bits` without a value only says the client could take one.
    client_bits_offered: bool,
}

/// The `permessage-deflate` entries of a header value. Any malformed one fails the header.
fn offers(header: &str) -> Result<Vec<Offer>, BadHeader> {
    let mut found = Vec::new();
    for extension in header.split(',') {
        let mut parts = extension.split(';').map(str::trim);
        let name = parts
            .next()
            .filter(|name| !name.is_empty())
            .ok_or(BadHeader)?;
        if name != NAME {
            continue;
        }
        let mut offer = Offer::default();
        for part in parts {
            let (key, value) = match part.split_once('=') {
                Some((key, value)) => (key.trim(), Some(value.trim().trim_matches('"'))),
                None => (part, None),
            };
            let params = &mut offer.params;
            let bits = || {
                value
                    .and_then(|value| value.parse::<u8>().ok())
                    .filter(|bits| (8..=15).contains(bits))
                    .ok_or(BadHeader)
            };
            let seen = match (key, value) {
                ("server_no_context_takeover", None) => {
                    std::mem::replace(&mut params.server_no_context_takeover, true)
                }
                ("client_no_context_takeover", None) => {
                    std::mem::replace(&mut params.client_no_context_takeover, true)
                }
                ("server_max_window_bits", Some(_)) => {
                    params.server_max_window_bits.replace(bits()?).is_some()
                }
                ("client_max_window_bits", value) => {
                    if value.is_some() {
                        params.client_max_window_bits = Some(bits()?);
                    }
                    std::mem::replace(&mut offer.client_bits_offered, true)
                }
                _ => return Err(BadHeader),
            };
            if seen {
                return Err(BadHeader);
            }
        }
        found.push(offer);
    }
    Ok(found)
}

impl Params {
    fn header(&self) -> String {
        let mut header = NAME.to_owned();
        if self.server_no_context_takeover {
            header.push_str("; server_no_context_takeover");
        }
        if self.client_no_context_takeover {
            header.push_str("; client_no_context_takeover");
        }
        if let Some(bits) = self.server_max_window_bits {
            header.push_str(&format!("; server_max_window_bits={bits}"));
        }
        if let Some(bits) = self.client_max_window_bits {
            header.push_str(&format!("; client_max_window_bits={bits}"));
        }
        header
    }

    /// What the server answers to a client's offers, or `None` for no compression.
    pub(super) fn accept_offer(header: &str) -> Result<Option<(Self, String)>, BadHeader> {
        // Raw deflate has no 256-byte window, so an offer demanding one cannot be honored.
        Ok(offers(header)?
            .into_iter()
            .find(|offer| offer.params.server_max_window_bits != Some(8))
            .map(|offer| (offer.params, offer.params.header())))
    }

    /// Reads the server's answer to [`CLIENT_OFFER`].
    pub(super) fn accept_response(header: &str) -> Result<Option<Self>, BadHeader> {
        match offers(header)?.as_slice() {
            [] => Ok(None),
            [answer] => Ok(Some(answer.params)),
            _ => Err(BadHeader),
        }
    }

    /// The state for the side that `is_server` says this is.
    pub(super) fn codecs(self, is_server: bool) -> (Compressor, Decompressor) {
        let (bits, own_reset, peer_reset) = if is_server {
            (
                self.server_max_window_bits,
                self.server_no_context_takeover,
                self.client_no_context_takeover,
            )
        } else {
            (
                self.client_max_window_bits,
                self.client_no_context_takeover,
                self.server_no_context_takeover,
            )
        };
        (
            Compressor {
                // A compressor may always use a smaller window than agreed, but not below 9.
                window_bits: bits.unwrap_or(15).max(9),
                reset_each: own_reset,
                state: None,
            },
            Decompressor {
                reset_each: peer_reset,
                state: None,
            },
        )
    }
}

/// Compresses the messages of one direction. The state is allocated on first use.
#[derive(Debug)]
pub(super) struct Compressor {
    state: Option<Compress>,
    window_bits: u8,
    reset_each: bool,
}

impl Compressor {
    /// Appends the compressed form of `data`, which must not be empty.
    #[cfg(test)]
    pub(super) fn compress(&mut self, data: &[u8], out: &mut Vec<u8>) -> std::io::Result<()> {
        self.compress_parts(&[], data, out)
    }

    /// Appends the compressed form of `prefix` followed by `data`, which must not both be empty.
    pub(super) fn compress_parts(
        &mut self,
        prefix: &[u8],
        data: &[u8],
        out: &mut Vec<u8>,
    ) -> std::io::Result<()> {
        let state = self.state.get_or_insert_with(|| {
            Compress::new_with_window_bits(Compression::default(), false, self.window_bits)
        });
        let start = out.len();
        let inputs = [(prefix, FlushCompress::None), (data, FlushCompress::Sync)];
        for (input, flush) in inputs {
            if input.is_empty() && flush == FlushCompress::None {
                continue;
            }
            let mut consumed = 0;
            loop {
                out.reserve((input.len() - consumed) / 2 + 64);
                let before = state.total_in();
                state
                    .compress_vec(&input[consumed..], out, flush)
                    .map_err(std::io::Error::other)?;
                consumed += (state.total_in() - before) as usize;
                let done = if flush == FlushCompress::Sync {
                    // Spare room left means the flush is complete.
                    consumed == input.len() && out.len() < out.capacity()
                } else {
                    consumed == input.len()
                };
                if done {
                    break;
                }
            }
        }
        if !out[start..].ends_with(&TAIL) {
            return Err(std::io::Error::other("deflate did not flush"));
        }
        out.truncate(out.len() - TAIL.len());
        if self.reset_each {
            state.reset();
        }
        Ok(())
    }

    /// Frees the state, about 300 KiB. The next message starts a new stream without history,
    /// which the peer's decompressor reads like any other block.
    pub(super) fn release(&mut self) {
        self.state = None;
    }

    pub(super) fn is_allocated(&self) -> bool {
        self.state.is_some()
    }
}

/// Decompresses the messages of one direction.
#[derive(Debug)]
pub(super) struct Decompressor {
    state: Option<Decompress>,
    reset_each: bool,
}

#[derive(Debug)]
pub(super) enum InflateError {
    TooLong,
    Corrupt,
}

impl Decompressor {
    /// The message behind `data`, refusing to grow past `limit` bytes.
    pub(super) fn decompress(
        &mut self,
        data: &[u8],
        limit: usize,
    ) -> Result<Vec<u8>, InflateError> {
        let state = self.state.get_or_insert_with(|| Decompress::new(false));
        let mut out = Vec::with_capacity(data.len().saturating_mul(3).clamp(64, 64 * 1024));
        'input: for input in [data, &TAIL] {
            let mut consumed = 0;
            loop {
                if out.len() == out.capacity() {
                    out.reserve(out.len().max(64));
                }
                let (before_in, before_out) = (state.total_in(), out.len());
                let status = state
                    .decompress_vec(&input[consumed..], &mut out, FlushDecompress::Sync)
                    .map_err(|_| InflateError::Corrupt)?;
                consumed += (state.total_in() - before_in) as usize;
                if out.len() > limit {
                    return Err(InflateError::TooLong);
                }
                // A peer may end its stream with each message.
                if status == Status::StreamEnd {
                    state.reset(false);
                    break 'input;
                }
                if consumed == input.len() && out.len() < out.capacity() {
                    break;
                }
                if state.total_in() == before_in
                    && out.len() == before_out
                    && out.len() < out.capacity()
                {
                    return Err(InflateError::Corrupt);
                }
            }
        }
        if self.reset_each {
            state.reset(false);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_context_and_survives_a_released_compressor() {
        let (mut compressor, _) = Params::default().codecs(true);
        let (_, mut decompressor) = Params::default().codecs(false);
        let message = br#"{"_tag":"Chunk","requestId":1,"values":["the same words"]}"#;
        let mut sizes = Vec::new();
        for round in 0..6 {
            if round == 3 {
                compressor.release();
            }
            let mut out = Vec::new();
            compressor.compress(message, &mut out).unwrap();
            sizes.push(out.len());
            assert_eq!(decompressor.decompress(&out, 1024).unwrap(), message);
        }
        assert!(sizes[1] < sizes[0] / 2, "context takeover: {sizes:?}");
        assert!(sizes[3] > sizes[2], "release drops the history: {sizes:?}");
    }

    #[test]
    fn handles_output_larger_than_its_first_buffer_and_stops_at_the_limit() {
        let (mut compressor, _) = Params::default().codecs(true);
        let (_, mut decompressor) = Params::default().codecs(false);
        let zeros = vec![0u8; 4 * 1024 * 1024];
        let noise: Vec<u8> = (0..300_000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8)
            .collect();
        for data in [&zeros, &noise] {
            let mut out = Vec::new();
            compressor.compress(data, &mut out).unwrap();
            assert_eq!(&decompressor.decompress(&out, data.len()).unwrap(), data);
        }
        let mut out = Vec::new();
        compressor.compress(&zeros, &mut out).unwrap();
        assert!(matches!(
            decompressor.decompress(&out, 1024),
            Err(InflateError::TooLong)
        ));
    }
}
