//! Turns a user's text and files into the content blocks of `session/prompt`.
//!
//! Replaces `buildAntigravityPrompt` in `AntigravityAcpSupport.ts`.

use std::io;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

use crate::error::Error;

const MIB: u64 = 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 10 * MIB;
const MAX_AUDIO_BYTES: u64 = 20 * MIB;
const MAX_TEXT_BYTES: u64 = MIB;
const MAX_TOTAL_BYTES: u64 = 50 * MIB;
/// `agy` rejects a prompt whose decoded image and audio data exceeds this.
const MAX_INLINE_MEDIA_BYTES: u64 = 30 * MIB;

const IMAGE_TYPES: [&str; 4] = ["image/bmp", "image/jpeg", "image/png", "image/webp"];
const AUDIO_TYPES: [&str; 11] = [
    "audio/aac",
    "audio/flac",
    "audio/mp3",
    "audio/mpeg",
    "audio/mp4",
    "audio/m4a",
    "audio/x-m4a",
    "audio/ogg",
    "audio/wav",
    "audio/x-wav",
    "audio/webm",
];
const TEXT_TYPES: [&str; 8] = [
    "application/json",
    "application/ld+json",
    "application/javascript",
    "application/typescript",
    "application/xml",
    "application/yaml",
    "application/x-yaml",
    "application/x-sh",
];
const TEXT_EXTENSIONS: &str = "txt md mdx json jsonl yaml yml toml xml csv tsv js jsx mjs cjs \
    ts tsx html css scss less py rs go java kt swift c h cc cpp hpp cs rb php sh bash zsh sql \
    graphql svelte vue log diff patch ini conf";

/// Which list the client put a file in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentKind {
    Image,
    File,
}

/// One file of a turn. The text of the turn already names its path.
#[derive(Debug, Clone)]
pub struct Attachment {
    pub kind: AttachmentKind,
    pub name: String,
    pub mime_type: String,
    pub path: PathBuf,
    /// A long paste stored as a file: left out so the agent can search it instead.
    pub pasted_text: bool,
}

fn invalid(message: String) -> Error {
    Error::Invalid(message)
}

async fn read_up_to(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    tokio::fs::File::open(path)
        .await?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .await?;
    Ok(bytes)
}

fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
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

/// The text of a UTF-8 or UTF-16 file; `None` for anything else or for binary data.
fn decode_text(bytes: &[u8]) -> Option<String> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let (pairs, odd) = rest.as_chunks::<2>();
        if !odd.is_empty() {
            return None;
        }
        String::from_utf16(&pairs.iter().map(|pair| unit(*pair)).collect::<Vec<_>>()).ok()
    };
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            String::from_utf8(bytes.to_vec()).ok()
        }
    }?;
    (!text.contains('\0')).then_some(text)
}

/// The blocks for a turn, given the agent's `promptCapabilities`. Files the agent cannot take
/// inline are left to the path in the text.
///
/// # Errors
///
/// When an attachment cannot be read, an image is too large or nothing is left to send.
pub async fn prompt_blocks(
    text: &str,
    attachments: &[Attachment],
    capabilities: &Value,
) -> Result<Vec<Value>, Error> {
    let mut blocks = Vec::new();
    if !text.trim().is_empty() {
        blocks.push(json!({"type": "text", "text": text.trim()}));
    }
    let mut total = 0;
    let mut inline_media = 0;
    for attachment in attachments {
        let name = &attachment.name;
        let unreadable = || invalid(format!("Could not read attachment '{name}'."));
        let mime = attachment
            .mime_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let file = attachment.kind == AttachmentKind::File;
        let image = !file && IMAGE_TYPES.contains(&mime.as_str());
        let audio = file && AUDIO_TYPES.contains(&mime.as_str());
        let pdf = file && mime == "application/pdf";
        let textual = file
            && (mime.starts_with("text/")
                || TEXT_TYPES.contains(&mime.as_str())
                || Path::new(name)
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        let extension = extension.to_ascii_lowercase();
                        TEXT_EXTENSIONS
                            .split_ascii_whitespace()
                            .any(|known| known == extension)
                    }));
        let takes = |capability: &str| capabilities[capability] == true;
        let path_only = if !file {
            !image || !takes("image")
        } else if audio {
            attachment.pasted_text || !takes("audio")
        } else {
            attachment.pasted_text || !(pdf || textual) || !takes("embeddedContext")
        };
        let info = tokio::fs::metadata(&attachment.path)
            .await
            .map_err(|_| unreadable())?;
        if !info.is_file() {
            return Err(unreadable());
        }
        if path_only {
            continue;
        }
        let size = info.len();
        let limit = match () {
            () if image => MAX_IMAGE_BYTES,
            () if audio => MAX_AUDIO_BYTES,
            () if pdf => MAX_TOTAL_BYTES,
            () => MAX_TEXT_BYTES,
        };
        if file && (size > limit || total + size > MAX_TOTAL_BYTES) {
            continue;
        }
        // The text already lists the path, so media past agy's budget stays path-only.
        if (image || audio) && size <= limit && inline_media + size > MAX_INLINE_MEDIA_BYTES {
            continue;
        }
        if size > limit || total + size > MAX_TOTAL_BYTES {
            return Err(invalid(format!(
                "Image '{name}' is too large. Antigravity accepts images up to 10 MiB and 50 MiB of native attachments per message."
            )));
        }
        let uri = url::Url::from_file_path(&attachment.path)
            .map_err(|()| invalid(format!("Invalid attachment '{name}'.")))?;
        if pdf {
            total += size;
            blocks.push(json!({
                "type": "resource_link", "uri": uri.as_str(), "name": name,
                "mimeType": mime, "size": size,
            }));
            continue;
        }
        let bytes = read_up_to(&attachment.path, limit)
            .await
            .map_err(|_| unreadable())?;
        let read = bytes.len() as u64;
        let media = if image || audio { read } else { 0 };
        if read > limit
            || total + read > MAX_TOTAL_BYTES
            || inline_media + media > MAX_INLINE_MEDIA_BYTES
        {
            return Err(invalid(format!(
                "Attachment '{name}' changed while being read and is too large."
            )));
        }
        if image {
            let mime = sniff_image(&bytes).unwrap_or(&mime);
            blocks.push(json!({"type": "image", "data": BASE64.encode(&bytes), "mimeType": mime}));
        } else if audio {
            blocks.push(json!({"type": "audio", "data": BASE64.encode(&bytes), "mimeType": mime}));
        } else {
            let Some(text) = decode_text(&bytes) else {
                continue;
            };
            blocks.push(json!({
                "type": "resource",
                "resource": {"uri": uri.as_str(), "mimeType": mime, "text": text},
            }));
        }
        total += read;
        inline_media += media;
    }
    if blocks.is_empty() {
        return Err(invalid(
            "A turn requires text or supported attachments.".into(),
        ));
    }
    Ok(blocks)
}
