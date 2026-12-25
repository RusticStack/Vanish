//! The user message a prompt sends: text, images and PDFs, within what one request can hold.

use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

use crate::event::{Event, Status};

/// Leaves room below the API's 32 MB request limit for instructions and framing.
const MAX_BYTES: u64 = 28 * 1024 * 1024;
/// The limit of models with less than a 1M-token context window.
const MAX_PAGES: u32 = 100;
const MAX_PDF_BYTES: u64 = 20 * 1024 * 1024;
const IMAGE_TYPES: [&str; 4] = ["image/gif", "image/jpeg", "image/png", "image/webp"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentKind {
    Image,
    /// Sent along only when it is a PDF of known page count that fits.
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub id: String,
    pub kind: AttachmentKind,
    pub path: PathBuf,
    pub mime_type: String,
}

/// What a conversation's history already holds of the little one request can carry. Keep it
/// with the conversation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AttachmentBudget {
    pub bytes_used: u64,
    pub pages_used: u32,
    /// What was there when a compaction started, which is what it frees.
    compacting: Option<(u64, u32)>,
}

impl AttachmentBudget {
    #[must_use]
    pub fn new(bytes_used: u64, pages_used: u32) -> Self {
        Self {
            bytes_used,
            pages_used,
            compacting: None,
        }
    }

    /// What a conversation rewound to the message `last` holds. `messages` are as
    /// [`crate::Claude::session_messages`] returns them: none from before the last compaction. Of a
    /// conversation rewound behind it nothing can be counted, so it holds all there is room for.
    #[must_use]
    pub fn rewound(messages: &[Value], last: &str) -> Self {
        let Some(end) = messages.iter().position(|message| message["uuid"] == last) else {
            return Self::new(MAX_BYTES, MAX_PAGES);
        };
        let mut budget = Self::default();
        let users = messages[..=end].iter().filter(|m| m["type"] == "user");
        for content in users.map(|m| &m["message"]["content"]) {
            if content.is_string() {
                budget.bytes_used += content.to_string().len() as u64;
                continue;
            }
            let blocks: Vec<&Value> = content
                .as_array()
                .into_iter()
                .flatten()
                .filter(|block| block["type"] != "tool_result")
                .collect();
            if blocks.is_empty() {
                continue;
            }
            budget.bytes_used += json!(blocks).to_string().len() as u64;
            for block in blocks.iter().filter(|b| b["type"] == "document") {
                // A document whose pages cannot be counted may use all of them.
                budget.pages_used += block["source"]["data"]
                    .as_str()
                    .and_then(|data| STANDARD.decode(data).ok())
                    .and_then(|bytes| pdf_pages(&bytes))
                    .unwrap_or(MAX_PAGES);
            }
        }
        budget
    }

    /// Follows the session's compactions. [`crate::Session`] does this for its own budget.
    pub fn observe(&mut self, event: &Event) {
        let Event::Compaction { status, .. } = event else {
            return;
        };
        let before = (self.bytes_used, self.pages_used);
        match status {
            Status::Running => self.compacting = Some(before),
            Status::Completed => {
                // What was sent meanwhile is not part of the summary and stays.
                let (bytes, pages) = self.compacting.take().unwrap_or(before);
                self.bytes_used = self.bytes_used.saturating_sub(bytes);
                self.pages_used = self.pages_used.saturating_sub(pages);
            }
            Status::Failed | Status::Interrupted | Status::Cancelled => self.compacting = None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AttachmentError {
    #[error("Unsupported Claude image attachment type '{0}'")]
    UnsupportedImage(String),
    #[error("Failed to read attachment '{id}'")]
    Unreadable {
        id: String,
        #[source]
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, Default)]
pub struct UserMessage {
    /// The prompt, already naming the paths of the attachments.
    pub text: String,
    /// Set to steer a running turn, for example `next`.
    pub priority: Option<String>,
    pub uuid: Option<String>,
    pub attachments: Vec<Attachment>,
}

fn base64_cost(len: u64) -> u64 {
    4 * len.div_ceil(3) + 128
}

/// The type of an image by its first bytes, for the kinds Claude reads.
#[must_use]
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

/// The file's bytes, or `None` when it is not a plain file of at most `limit` bytes.
async fn read_within(path: &PathBuf, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    let file = tokio::fs::File::open(path).await?;
    let metadata = file.metadata().await?;
    if !metadata.is_file() || metadata.len() > limit {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or_default());
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .await?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

impl UserMessage {
    /// The SDK's `SDKUserMessage`, for [`crate::Session::send`].
    ///
    /// # Errors
    ///
    /// When an image has an unsupported type or cannot be read. Files that cannot go along are
    /// left to the path in the text.
    pub async fn build(&self, budget: &mut AttachmentBudget) -> Result<Value, AttachmentError> {
        let content = if self.attachments.is_empty() {
            let content = json!(self.text);
            budget.bytes_used += content.to_string().len() as u64;
            content
        } else {
            Value::Array(self.blocks(budget).await?)
        };
        let mut message = json!({
            "type": "user",
            "message": { "role": "user", "content": content },
            "parent_tool_use_id": null,
        });
        if let Some(priority) = &self.priority {
            message["priority"] = json!(priority);
        }
        if let Some(uuid) = &self.uuid {
            message["uuid"] = json!(uuid);
        }
        Ok(message)
    }

    async fn blocks(&self, budget: &mut AttachmentBudget) -> Result<Vec<Value>, AttachmentError> {
        let text = json!({ "type": "text", "text": self.text });
        budget.bytes_used += format!("[{text}]").len() as u64;

        // Images are reserved before any document, including those listed after one.
        let mut blocks: Vec<Option<Value>> = vec![None; self.attachments.len()];
        for (block, attachment) in blocks.iter_mut().zip(&self.attachments) {
            if attachment.kind != AttachmentKind::Image {
                continue;
            }
            let declared = attachment.mime_type.as_str();
            if !IMAGE_TYPES.contains(&declared) {
                return Err(AttachmentError::UnsupportedImage(declared.to_owned()));
            }
            let unreadable = |source| AttachmentError::Unreadable {
                id: attachment.id.clone(),
                source,
            };
            let remaining = MAX_BYTES.saturating_sub(budget.bytes_used);
            let Some(bytes) = read_within(&attachment.path, remaining)
                .await
                .map_err(unreadable)?
            else {
                continue;
            };
            let cost = base64_cost(bytes.len() as u64);
            if cost > remaining {
                continue;
            }
            budget.bytes_used += cost;
            *block = Some(json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": image_type(&bytes).unwrap_or(declared),
                    "data": STANDARD.encode(&bytes),
                },
            }));
        }
        for (block, attachment) in blocks.iter_mut().zip(&self.attachments) {
            if attachment.kind == AttachmentKind::File {
                *block = document(attachment, budget).await;
            }
        }
        let mut content: Vec<Value> = blocks.into_iter().flatten().collect();
        if !self.text.is_empty() {
            content.push(text);
        }
        Ok(content)
    }
}

async fn document(attachment: &Attachment, budget: &mut AttachmentBudget) -> Option<Value> {
    let mime = attachment
        .mime_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    let pages_left = MAX_PAGES.saturating_sub(budget.pages_used);
    if pages_left == 0 || !mime.eq_ignore_ascii_case("application/pdf") {
        return None;
    }
    let bytes_left = MAX_BYTES.saturating_sub(budget.bytes_used);
    let limit = MAX_PDF_BYTES.min(bytes_left.saturating_sub(1024) * 3 / 4);
    let bytes = read_within(&attachment.path, limit).await.ok().flatten()?;
    let Some(pages) = pdf_pages(&bytes) else {
        tracing::debug!("PDF page count is unknown; keeping the attachment path-only");
        return None;
    };
    let cost = base64_cost(bytes.len() as u64);
    if pages > pages_left || cost > bytes_left {
        return None;
    }
    budget.pages_used += pages;
    budget.bytes_used += cost;
    Some(json!({
        "type": "document",
        "source": { "type": "base64", "media_type": "application/pdf", "data": STANDARD.encode(&bytes) },
    }))
}

fn find(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let tail = bytes.get(from..)?;
    tail.windows(needle.len())
        .position(|w| w == needle)
        .map(|at| from + at)
}

fn is_delimiter(byte: u8) -> bool {
    byte <= 32 || b"()<>[]{}/%".contains(&byte)
}

fn skip_comment(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
        i += 1;
    }
    i
}

/// The page count of a PDF, without decoding any stream: only an explicit, uncompressed page
/// tree whose `/Count` agrees with the visible page objects is accepted.
fn pdf_pages(bytes: &[u8]) -> Option<u32> {
    let tail = &bytes[bytes.len().saturating_sub(1024)..];
    if !bytes.starts_with(b"%PDF-") || find(tail, b"%%EOF", 0).is_none() {
        return None;
    }
    let (mut pages, mut count) = (0u32, 0u32);
    let (mut catalog, mut page_tree) = (false, false);
    let mut previous: &[u8] = b"";
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'%' {
            i = skip_comment(bytes, i);
            continue;
        }
        if byte <= 32 {
            i += 1;
            continue;
        }
        if previous == b"/Type" && byte != b'/' {
            return None;
        }
        if previous == b"/Kids" {
            if byte != b'[' {
                return None;
            }
            previous = b"";
        }
        if byte == b'(' {
            let mut depth = 1u32;
            i += 1;
            while i < bytes.len() && depth > 0 {
                match bytes[i] {
                    b'\\' => i += 1,
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            if depth != 0 {
                return None;
            }
            previous = b"";
            continue;
        }
        if byte == b'<' {
            i = if bytes.get(i + 1) == Some(&b'<') {
                i + 2
            } else {
                find(bytes, b">", i + 1)? + 1
            };
            previous = b"";
            continue;
        }
        if is_delimiter(byte) && byte != b'/' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < bytes.len() && !is_delimiter(bytes[i]) {
            i += 1;
        }
        if i - start > 64 {
            return None;
        }
        let token = &bytes[start..i];
        if token.contains(&b'#') || matches!(token, b"/ObjStm" | b"/XRef" | b"/Encrypt" | b"/Prev")
        {
            return None;
        }
        if token == b"stream" {
            i = find(bytes, b"endstream", i)? + b"endstream".len();
            previous = b"";
            continue;
        }
        if previous == b"/Type" {
            pages += u32::from(token == b"/Page");
            catalog |= token == b"/Catalog";
            page_tree |= token == b"/Pages";
        }
        if previous == b"/Count" {
            if token.len() > 9 || token[0] == b'0' || !token.iter().all(u8::is_ascii_digit) {
                return None;
            }
            let mut next = i;
            while next < bytes.len() {
                if bytes[next] <= 32 {
                    next += 1;
                } else if bytes[next] == b'%' {
                    next = skip_comment(bytes, next);
                } else {
                    break;
                }
            }
            // A second number is an indirect reference, not a page count.
            if next < bytes.len() && !is_delimiter(bytes[next]) {
                return None;
            }
            count = count.max(std::str::from_utf8(token).ok()?.parse().ok()?);
        }
        previous = token;
    }
    (catalog && page_tree && pages > 0 && count == pages).then_some(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE_PAGE: &[u8] = b"%PDF-1.4\n1 0 obj<</Type /Catalog /Pages 2 0 R>>endobj\n2 0 obj<</Type /Pages /Kids [3 0 R] /Count 1>>endobj\n3 0 obj<</Type /Page>>endobj\n%%EOF";

    #[test]
    fn a_compaction_frees_what_it_summarized() {
        let compaction = |status| Event::Compaction {
            id: "c".to_owned(),
            status,
            before_tokens: None,
            after_tokens: None,
        };
        let mut budget = AttachmentBudget::new(100, 3);
        budget.observe(&compaction(Status::Running));
        budget.bytes_used += 7;
        budget.observe(&compaction(Status::Completed));
        assert_eq!((budget.bytes_used, budget.pages_used), (7, 0));

        budget.observe(&compaction(Status::Running));
        budget.observe(&compaction(Status::Failed));
        assert_eq!(budget.bytes_used, 7);
    }

    #[test]
    fn a_rewound_conversation_holds_what_is_left_of_it() {
        let row = |uuid: &str, role: &str, content: Value| json!({ "uuid": uuid, "type": role, "message": { "content": content } });
        let pdf = json!({ "type": "document", "source": { "data": STANDARD.encode(ONE_PAGE) } });
        let history = [
            row("1", "user", json!([pdf])),
            row("2", "assistant", json!("not the user's")),
            row(
                "3",
                "user",
                json!([{ "type": "tool_result", "content": "no attachment" }, pdf]),
            ),
            row("4", "assistant", json!([])),
        ];
        let used = |last| {
            let budget = AttachmentBudget::rewound(&history, last);
            (budget.bytes_used, budget.pages_used)
        };
        let one = json!([pdf]).to_string().len() as u64;
        assert_eq!(used("2"), (one, 1));
        assert_eq!(used("4"), (2 * one, 2));
        // The program lists no message from before its last compaction.
        assert_eq!(used("0"), (MAX_BYTES, MAX_PAGES));
    }

    #[test]
    fn counts_only_an_explicit_page_tree() {
        assert_eq!(pdf_pages(ONE_PAGE), Some(1));
        let compressed = [&ONE_PAGE[..ONE_PAGE.len() - 5], b"/ObjStm\n%%EOF"].concat();
        assert_eq!(pdf_pages(&compressed), None);
    }

    #[tokio::test]
    async fn images_and_pdfs_go_along_in_order_within_the_budget() {
        let dir = tempfile::tempdir().expect("temp dir");
        let png = dir.path().join("a.png");
        let pdf = dir.path().join("b.pdf");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nrest").expect("write png");
        std::fs::write(&pdf, ONE_PAGE).expect("write pdf");
        let attachment = |id: &str, kind, path: &PathBuf, mime: &str| Attachment {
            id: id.to_owned(),
            kind,
            path: path.clone(),
            mime_type: mime.to_owned(),
        };
        let message = UserMessage {
            text: "look".to_owned(),
            attachments: vec![
                attachment("p", AttachmentKind::File, &pdf, "application/pdf"),
                attachment("i", AttachmentKind::Image, &png, "image/jpeg"),
            ],
            ..UserMessage::default()
        };
        let mut budget = AttachmentBudget::default();
        let built = message.build(&mut budget).await.expect("builds");
        let content = &built["message"]["content"];
        assert_eq!(content[0]["type"], "document");
        assert_eq!(content[1]["source"]["media_type"], "image/png");
        assert_eq!(content[2], json!({ "type": "text", "text": "look" }));
        assert_eq!(budget.pages_used, 1);

        let mut full = AttachmentBudget::new(MAX_BYTES, 0);
        let built = message.build(&mut full).await.expect("builds");
        assert_eq!(
            built["message"]["content"],
            json!([{ "type": "text", "text": "look" }])
        );
    }
}
