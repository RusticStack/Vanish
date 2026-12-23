//! A message as Codex takes it (`toCodexInput`): the text with the paths of its files, then
//! images inline and audio by path.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use vanish_codex::Input;
use vanish_contracts::ChatAttachment;

use crate::sessions::attachments::{attachment_path, text_with_attachment_paths};

#[derive(Debug, thiserror::Error)]
pub(super) enum InputError {
    #[error("Invalid attachment id '{0}'")]
    InvalidAttachment(String),
    #[error("Failed to read attachment '{id}'.")]
    Unreadable {
        id: String,
        #[source]
        source: io::Error,
    },
    #[error("Turn requires non-empty text or attachments.")]
    Empty,
}

/// Codex caps each audio data URL at 50 MiB; base64 comes in blocks of four.
const AUDIO_ENCODED_BUDGET: u64 = 50 * 1024 * 1024;
const AUDIO_FILE_BUDGET: u64 = (AUDIO_ENCODED_BUDGET - 24) / 4 * 3;
/// A turn's audio decoded as 24 kHz PCM16.
const AUDIO_DECODED_BUDGET: u64 = 64 * 1024 * 1024;
const AUDIO_EXTENSIONS: [&str; 5] = ["wav", "mp3", "m4a", "ogg", "webm"];
const IMAGE_TYPES: [&str; 4] = ["image/gif", "image/jpeg", "image/png", "image/webp"];

/// Reads files: run off the async threads.
pub(super) fn codex_input(
    text: &str,
    attachments: &[ChatAttachment],
    dir: &Path,
    send_audio: bool,
) -> Result<Vec<Input>, InputError> {
    let mut input = Vec::new();
    let text = text_with_attachment_paths(text, attachments, dir);
    if !text.is_empty() {
        input.push(Input::Text(text));
    }
    let mut audio_bytes = 0;
    let mut decoded_bytes = 0;
    let mut oversized = false;
    for attachment in attachments {
        let file = match attachment {
            ChatAttachment::Image(image)
                if IMAGE_TYPES.contains(&image.mime_type.to_ascii_lowercase().as_str()) =>
            {
                let path = attachment_path(dir, attachment)
                    .ok_or_else(|| InputError::InvalidAttachment(image.id.clone()))?;
                let bytes = std::fs::read(path).map_err(|source| InputError::Unreadable {
                    id: image.id.clone(),
                    source,
                })?;
                let mime = image_type(&bytes).unwrap_or(&image.mime_type);
                input.push(Input::Image(format!(
                    "data:{mime};base64,{}",
                    STANDARD.encode(&bytes)
                )));
                continue;
            }
            ChatAttachment::File(file) => file,
            _ => continue,
        };
        let extension = Path::new(&file.name)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !send_audio
            || !AUDIO_EXTENSIONS.contains(&extension.as_str())
            || oversized
            || audio_bytes > AUDIO_ENCODED_BUDGET
            || decoded_bytes > AUDIO_DECODED_BUDGET
        {
            continue;
        }
        let Some(path) = attachment_path(dir, attachment) else {
            continue;
        };
        let remaining = AUDIO_ENCODED_BUDGET - audio_bytes;
        // A queued message can outlive its file; audio that cannot be read is left as a path.
        let Ok(Some((size, decoded))) = audio_size(&path, &extension, remaining) else {
            continue;
        };
        oversized |= size > AUDIO_FILE_BUDGET;
        audio_bytes += size;
        decoded_bytes += decoded;
        input.push(Input::LocalAudio(path.to_string_lossy().into_owned()));
    }
    // Audio goes natively only when every clip and the request as a whole fit.
    if oversized || audio_bytes > AUDIO_ENCODED_BUDGET || decoded_bytes > AUDIO_DECODED_BUDGET {
        input.retain(|item| !matches!(item, Input::LocalAudio(_)));
        return Ok(input);
    }
    if input.is_empty() {
        return Err(InputError::Empty);
    }
    Ok(input)
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// Up to `length` bytes from `at`; fewer at the end of the file.
fn read_at(file: &mut File, at: u64, length: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(at))?;
    let mut bytes = Vec::new();
    file.take(length as u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The file's size and decoded size, or `None` when it is not audio.
fn audio_size(path: &PathBuf, extension: &str, remaining: u64) -> io::Result<Option<(u64, u64)>> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if !is_audio(&mut file, extension, size)? {
        return Ok(None);
    }
    let decoded = if size > remaining {
        size
    } else {
        decoded_size(&mut file, extension, size)?
    };
    Ok(Some((size, decoded)))
}

fn is_audio(file: &mut File, extension: &str, size: u64) -> io::Result<bool> {
    if extension == "m4a" {
        return is_audio_mp4(file, size);
    }
    let length = if extension == "webm" { 64 * 1024 } else { 2048 };
    let bytes = read_at(file, 0, length)?;
    if bytes.len() < 12 {
        return Ok(false);
    }
    Ok(match extension {
        "wav" => has_wav_header(&bytes, size),
        "mp3" => {
            let start = mp3_audio_start(&bytes);
            if start == 0 {
                mp3_starts_a_frame(&bytes)
            } else if start >= size {
                false
            } else {
                mp3_starts_a_frame(&read_at(file, start, 2048)?)
            }
        }
        "ogg" => is_ogg_audio(&bytes),
        "webm" => is_audio_webm(&bytes),
        _ => false,
    })
}

fn big_endian(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |value, byte| (value << 8) | u64::from(*byte))
}

fn little_endian(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0, |value, byte| (value << 8) | u64::from(*byte))
}

fn has_wav_header(bytes: &[u8], size: u64) -> bool {
    if size <= 44 || !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return false;
    }
    // Streaming encoders can leave the length unknown.
    let length = little_endian(&bytes[4..8]);
    length == u64::from(u32::MAX) || length + 8 <= size
}

const MPEG1_LAYER3_KBPS: [u32; 15] = [
    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];
const MPEG2_LAYER3_KBPS: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
const MPEG1_RATES: [u32; 3] = [44_100, 48_000, 32_000];

/// Length and duration of the Layer III frame whose header starts `bytes`.
fn mp3_frame(bytes: &[u8]) -> Option<(usize, f64)> {
    let &[sync, flags, info, ..] = bytes else {
        return None;
    };
    if sync != 0xff || flags & 0xe0 != 0xe0 {
        return None;
    }
    let version = (flags >> 3) & 3;
    if version == 1 || (flags >> 1) & 3 != 1 {
        return None;
    }
    let mpeg1 = version == 3;
    let table = if mpeg1 {
        &MPEG1_LAYER3_KBPS
    } else {
        &MPEG2_LAYER3_KBPS
    };
    let kbps = *table
        .get(usize::from(info >> 4))
        .filter(|kbps| **kbps > 0)?;
    let base = *MPEG1_RATES.get(usize::from((info >> 2) & 3))?;
    let rate = match version {
        3 => base,
        2 => base / 2,
        _ => base / 4,
    };
    let samples: u32 = if mpeg1 { 1152 } else { 576 };
    let length = (samples / 8 * kbps * 1000 / rate + u32::from((info >> 1) & 1)) as usize;
    Some((length, f64::from(samples) / f64::from(rate)))
}

/// Whether a whole frame starts at the first byte.
fn mp3_starts_a_frame(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && mp3_frame(bytes).is_some_and(|(length, _)| length <= bytes.len())
}

/// Where the audio starts after an ID3 tag, whose size is four 7-bit bytes.
fn mp3_audio_start(bytes: &[u8]) -> u64 {
    if bytes.len() < 10 || !bytes.starts_with(b"ID3") {
        return 0;
    }
    let tag = bytes[6..10]
        .iter()
        .fold(0u64, |size, byte| (size << 7) | u64::from(*byte));
    let footer = if bytes[3] == 4 && bytes[5] & 0x10 != 0 {
        10
    } else {
        0
    };
    10 + tag + footer
}

fn pcm16_bytes(seconds: f64) -> u64 {
    // The epsilon keeps float rounding over many frames from adding a sample.
    ((seconds * 24_000.0 - 1e-3).ceil().max(0.0) as u64) * 2
}

/// The decoded size from the frame headers; the file size when there are none.
fn mp3_decoded(file: &mut File, size: u64) -> io::Result<u64> {
    let start = mp3_audio_start(&read_at(file, 0, 10)?);
    if start >= size {
        return Ok(size);
    }
    let mut at = start;
    let mut seconds = 0.0;
    let mut carry = Vec::new();
    while at < size {
        let chunk = read_at(file, at, 64 * 1024)?;
        if chunk.is_empty() {
            break;
        }
        at += chunk.len() as u64;
        carry.extend_from_slice(&chunk);
        let mut offset = 0;
        while offset + 4 <= carry.len() {
            let Some((length, duration)) = mp3_frame(&carry[offset..]) else {
                offset += 1;
                continue;
            };
            if offset + length > carry.len() {
                break;
            }
            seconds += duration;
            offset += length;
        }
        carry.drain(..offset);
        if seconds > 0.0 && pcm16_bytes(seconds) > AUDIO_DECODED_BUDGET {
            return Ok(pcm16_bytes(seconds));
        }
    }
    Ok(if seconds > 0.0 {
        pcm16_bytes(seconds)
    } else {
        size
    })
}

/// WAV and MP3 are estimated decoded; other formats count their size on disk.
fn decoded_size(file: &mut File, extension: &str, size: u64) -> io::Result<u64> {
    match extension {
        "mp3" => return mp3_decoded(file, size),
        "wav" => {}
        _ => return Ok(size),
    }
    let mut byte_rate = 0;
    let mut at = 12;
    let mut chunks = 0;
    while at + 8 <= size && chunks < 64 {
        let bytes = read_at(file, at, 24)?;
        if bytes.len() < 8 {
            return Ok(size);
        }
        let length = little_endian(&bytes[4..8]);
        if &bytes[..4] == b"fmt " && bytes.len() >= 20 {
            byte_rate = little_endian(&bytes[16..20]);
        }
        if &bytes[..4] == b"data" {
            if byte_rate == 0 {
                return Ok(size);
            }
            // Streaming encoders can leave the data length unknown.
            let data = if length == 0 || at + 8 + length > size {
                size - at - 8
            } else {
                length
            };
            return Ok((data * 24_000).div_ceil(byte_rate) * 2);
        }
        // RIFF pads odd-sized chunks.
        at += 8 + length + length % 2;
        chunks += 1;
    }
    Ok(size)
}

fn is_ogg_audio(bytes: &[u8]) -> bool {
    if bytes.len() < 28 || !bytes.starts_with(b"OggS\x00\x02") {
        return false;
    }
    let packet = 27 + usize::from(bytes[26]);
    if packet == 27 || packet > bytes.len() || bytes[27] < 8 {
        return false;
    }
    let end = packet
        + bytes[27..packet]
            .iter()
            .map(|size| usize::from(*size))
            .sum::<usize>();
    // Another beginning-of-stream page can introduce a video stream.
    if end + 27 > bytes.len() || &bytes[end..end + 4] != b"OggS" || bytes[end + 5] & 2 != 0 {
        return false;
    }
    let signature = bytes.get(packet..packet + 8).unwrap_or_default();
    signature == b"OpusHead"
        || signature.starts_with(b"\x01vorbis")
        || signature.starts_with(b"\x7fFLAC")
        || signature == b"Speex   "
}

/// Follows the box sizes to the track handlers: phone recordings share the brand of video.
fn is_audio_mp4(file: &mut File, size: u64) -> io::Result<bool> {
    let mut at = 0;
    let mut audio = false;
    let mut movie_end = None;
    let mut boxes = 0;
    while at < movie_end.unwrap_or(size) && boxes < 48 {
        boxes += 1;
        let bytes = read_at(file, at, 32)?;
        if bytes.len() < 8 {
            return Ok(false);
        }
        let short = big_endian(&bytes[..4]);
        let kind = &bytes[4..8];
        let header: usize = if short == 1 { 16 } else { 8 };
        let end = movie_end.unwrap_or(size);
        if header == 16 && bytes.len() < 16 {
            return Ok(false);
        }
        // Size 0 means a top-level box runs to the end of the file.
        let length = if header == 16 {
            big_endian(&bytes[8..16])
        } else if short == 0 && movie_end.is_none() {
            end - at
        } else {
            short
        };
        if length < header as u64 || length > end - at || (at == 0 && kind != b"ftyp") {
            return Ok(false);
        }
        if kind == b"moov" {
            if movie_end.is_some() {
                return Ok(false);
            }
            movie_end = Some(at + length);
        }
        if movie_end.is_some() && kind == b"hdlr" {
            if length < header as u64 + 12 || bytes.len() < header + 12 {
                return Ok(false);
            }
            match &bytes[header + 8..header + 12] {
                b"vide" => return Ok(false),
                b"soun" => audio = true,
                _ => {}
            }
        }
        at += if matches!(kind, b"moov" | b"trak" | b"mdia") {
            header as u64
        } else {
            length
        };
    }
    Ok(Some(at) == movie_end && audio)
}

/// An EBML element: id, where its data starts and ends (`usize::MAX` when unknown).
fn webm_element(bytes: &[u8], at: usize) -> Option<(u64, usize, usize)> {
    let id_length = bytes.get(at)?.leading_zeros() as usize + 1;
    let size_at = at + id_length;
    let size_length = bytes.get(size_at)?.leading_zeros() as usize + 1;
    let start = size_at + size_length;
    if id_length > 4 || size_length > 8 || start > bytes.len() {
        return None;
    }
    let mask = if size_length == 8 {
        0
    } else {
        0xffu8 >> size_length
    };
    let size = bytes[size_at + 1..start]
        .iter()
        .fold(u64::from(bytes[size_at] & mask), |size, byte| {
            (size << 8) | u64::from(*byte)
        });
    // All data bits set means unknown size.
    let end = if size == (1u64 << (7 * size_length)) - 1 {
        usize::MAX
    } else {
        start.saturating_add(usize::try_from(size).unwrap_or(usize::MAX))
    };
    Some((big_endian(&bytes[at..size_at]), start, end))
}

fn is_audio_webm(bytes: &[u8]) -> bool {
    let Some((0x1a45_dfa3, start, header_end)) = webm_element(bytes, 0) else {
        return false;
    };
    let header = &bytes[start..header_end.min(bytes.len())];
    if !header.windows(4).any(|window| window == b"webm") {
        return false;
    }
    let Some((0x1853_8067, segment_start, segment_end)) = webm_element(bytes, header_end) else {
        return false;
    };
    let mut at = segment_start;
    while at < segment_end {
        let Some((id, start, end)) = webm_element(bytes, at) else {
            return false;
        };
        if end > bytes.len() || end > segment_end {
            return false;
        }
        at = end;
        if id != 0x1654_ae6b {
            continue;
        }
        // Tracks: every track must be audio.
        let mut audio = false;
        let mut position = start;
        while position < end {
            let Some((field, start, field_end)) = webm_element(bytes, position) else {
                return false;
            };
            if field_end > end {
                return false;
            }
            // Only TrackEntry is entered.
            position = if field == 0xae { start } else { field_end };
            if field == 0x83 {
                let width = field_end - start;
                if !(1..=4).contains(&width) || big_endian(&bytes[start..field_end]) != 2 {
                    return false;
                }
                audio = true;
            }
        }
        return audio;
    }
    false
}
