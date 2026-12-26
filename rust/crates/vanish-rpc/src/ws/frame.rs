//! RFC 6455 frame headers and masking.

pub(super) const CONTINUATION: u8 = 0x0;
pub(super) const TEXT: u8 = 0x1;
pub(super) const BINARY: u8 = 0x2;
pub(super) const CLOSE: u8 = 0x8;
pub(super) const PING: u8 = 0x9;
pub(super) const PONG: u8 = 0xA;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    pub(super) fin: bool,
    /// Set on the first frame of a compressed message.
    pub(super) compressed: bool,
    pub(super) opcode: u8,
    pub(super) mask: Option<[u8; 4]>,
    pub(super) len: u64,
}

/// The header at the start of `buf` and its size, or `None` while it is incomplete.
pub(super) fn parse(buf: &[u8]) -> Result<Option<(Header, usize)>, &'static str> {
    let Some(([first, second], mut rest)) = buf.split_first_chunk::<2>().map(|(a, b)| (*a, b))
    else {
        return Ok(None);
    };
    if first & 0x30 != 0 {
        return Err("reserved bits set");
    }
    let opcode = first & 0x0F;
    if !matches!(opcode, CONTINUATION | TEXT | BINARY | CLOSE | PING | PONG) {
        return Err("unknown opcode");
    }
    let len = match second & 0x7F {
        126 => {
            let Some((bytes, tail)) = rest.split_first_chunk::<2>() else {
                return Ok(None);
            };
            rest = tail;
            u64::from(u16::from_be_bytes(*bytes))
        }
        127 => {
            let Some((bytes, tail)) = rest.split_first_chunk::<8>() else {
                return Ok(None);
            };
            rest = tail;
            let len = u64::from_be_bytes(*bytes);
            if len >> 63 != 0 {
                return Err("length out of range");
            }
            len
        }
        short => u64::from(short),
    };
    let mask = if second & 0x80 != 0 {
        let Some((key, tail)) = rest.split_first_chunk::<4>() else {
            return Ok(None);
        };
        rest = tail;
        Some(*key)
    } else {
        None
    };
    let header = Header {
        fin: first & 0x80 != 0,
        compressed: first & 0x40 != 0,
        opcode,
        mask,
        len,
    };
    if header.opcode >= CLOSE && (!header.fin || header.len > 125 || header.compressed) {
        return Err("invalid control frame");
    }
    Ok(Some((header, buf.len() - rest.len())))
}

/// Appends one unfragmented frame to `out`, masking the payload when `mask` is given.
pub(super) fn write(
    out: &mut bytes::BytesMut,
    opcode: u8,
    compressed: bool,
    payload: &[u8],
    mask: Option<[u8; 4]>,
) {
    write_parts(out, opcode, compressed, &[], payload, mask);
}

/// Appends one unfragmented frame whose payload is `prefix` followed by `payload`.
pub(super) fn write_parts(
    out: &mut bytes::BytesMut,
    opcode: u8,
    compressed: bool,
    prefix: &[u8],
    payload: &[u8],
    mask: Option<[u8; 4]>,
) {
    let total = prefix.len() + payload.len();
    out.reserve(total + 14);
    out.extend_from_slice(&[0x80 | (u8::from(compressed) << 6) | opcode]);
    let masked = u8::from(mask.is_some()) << 7;
    match u16::try_from(total) {
        Ok(len) if len < 126 => out.extend_from_slice(&[masked | len as u8]),
        Ok(len) => {
            out.extend_from_slice(&[masked | 126]);
            out.extend_from_slice(&len.to_be_bytes());
        }
        Err(_) => {
            out.extend_from_slice(&[masked | 127]);
            out.extend_from_slice(&(total as u64).to_be_bytes());
        }
    }
    if let Some(key) = mask {
        out.extend_from_slice(&key);
        let start = out.len();
        if !prefix.is_empty() {
            out.extend_from_slice(prefix);
        }
        out.extend_from_slice(payload);
        apply_mask(&mut out[start..], key);
    } else {
        if !prefix.is_empty() {
            out.extend_from_slice(prefix);
        }
        out.extend_from_slice(payload);
    }
}

/// XORs `data` with the repeating `key`; applying it twice restores the data.
pub(super) fn apply_mask(data: &mut [u8], key: [u8; 4]) {
    let [a, b, c, d] = key;
    let wide = u64::from_ne_bytes([a, b, c, d, a, b, c, d]);
    let (words, tail) = data.as_chunks_mut::<8>();
    for word in words {
        *word = (u64::from_ne_bytes(*word) ^ wide).to_ne_bytes();
    }
    for (byte, key) in tail.iter_mut().zip(key.iter().cycle()) {
        *byte ^= key;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_length_form() {
        for len in [0, 1, 125, 126, 65_535, 65_536] {
            let payload = vec![7u8; len];
            let mut out = bytes::BytesMut::new();
            write(&mut out, BINARY, false, &payload, Some([1, 2, 3, 4]));
            let (header, size) = parse(&out).unwrap().unwrap();
            assert_eq!((header.len as usize, header.fin), (len, true));
            assert_eq!(out.len(), size + len);
            let mut data = out[size..].to_vec();
            apply_mask(&mut data, header.mask.unwrap());
            assert_eq!(data, payload);
            for cut in 0..size {
                assert_eq!(parse(&out[..cut]), Ok(None), "cut at {cut}");
            }
        }
    }

    #[test]
    fn rejects_what_the_protocol_forbids() {
        assert!(parse(&[0xA1, 0]).is_err(), "rsv2");
        assert!(parse(&[0x83, 0]).is_err(), "reserved opcode");
        assert!(parse(&[0x09, 0]).is_err(), "fragmented ping");
        assert!(parse(&[0x89, 126, 0, 200]).is_err(), "long ping");
    }
}
