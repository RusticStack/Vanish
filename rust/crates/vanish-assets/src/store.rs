//! The files of messages: taking pending uploads into a thread, storing pasted images, removal.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::Value;
use uuid::Uuid;
use vanish_contracts::{
    ChatAttachment, ChatImageAttachment, PersistChatAttachmentsError, PersistChatAttachmentsInput,
    UploadChatImageAttachment,
};
use vanish_office::Format;
use vanish_workspace::attachments::{
    Attachments, chat_stable_key, deterministic_attachment_id, file_extension, id_extension,
    id_thread_segment, image_extension, new_attachment_id, parse_base64_data_url,
};

use crate::images::LENIENT;

const PENDING: &str = "pending";
const MAX_FILES: usize = 100;
const MAX_IMAGE_BYTES: u64 = 80 * 1024 * 1024;

/// Why a message cannot be sent with its files. The text is shown to the sender.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ClaimError(String);

impl From<tokio::task::JoinError> for ClaimError {
    fn from(error: tokio::task::JoinError) -> Self {
        tracing::error!(%error, "attachments could not be claimed");
        Self("The attachments cannot be sent.".to_owned())
    }
}

/// A message's attachments, and the files copied for them.
#[derive(Debug, Default)]
pub struct Claimed {
    pub attachments: Vec<ChatAttachment>,
    /// For [`crate::Assets::release`] when the message is not taken after all.
    pub paths: Vec<String>,
}

struct Parts<'a> {
    id: &'a str,
    name: &'a str,
    mime_type: &'a str,
    size: u64,
}

fn parts(attachment: &ChatAttachment) -> Parts<'_> {
    match attachment {
        ChatAttachment::Image(a) => Parts {
            id: &a.id,
            name: &a.name,
            mime_type: &a.mime_type,
            size: a.size_bytes,
        },
        ChatAttachment::File(a) => Parts {
            id: &a.id,
            name: &a.name,
            mime_type: &a.mime_type,
            size: a.size_bytes,
        },
        ChatAttachment::Unknown(a) => Parts {
            id: &a.id,
            name: &a.name,
            mime_type: &a.mime_type,
            size: a.size_bytes,
        },
    }
}

fn is_sent_as_image(attachment: &ChatAttachment) -> bool {
    matches!(attachment, ChatAttachment::Image(_))
        || matches!(
            parts(attachment).mime_type.to_ascii_lowercase().as_str(),
            "image/gif" | "image/jpeg" | "image/png" | "image/webp"
        )
}

fn check_limits(attachments: &[ChatAttachment]) -> Result<(), ClaimError> {
    if attachments.len() > MAX_FILES {
        return Err(ClaimError(format!(
            "You can attach up to {MAX_FILES} files per message or question response."
        )));
    }
    let images = attachments
        .iter()
        .filter(|attachment| is_sent_as_image(attachment))
        .fold(0_u64, |total, image| {
            total.saturating_add(parts(image).size)
        });
    if images > MAX_IMAGE_BYTES {
        return Err(ClaimError(
            "Images can total up to 80 MiB per message or question response. Use smaller images or send fewer at once."
                .to_owned(),
        ));
    }
    let ids: HashSet<&str> = attachments.iter().map(|a| parts(a).id).collect();
    if ids.len() != attachments.len() {
        return Err(ClaimError(
            "Duplicate attachment ids are not allowed.".to_owned(),
        ));
    }
    Ok(())
}

fn is_svg(name: &str, mime_type: &str) -> bool {
    let mime_type = mime_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let generic = matches!(
        mime_type.as_str(),
        "" | "application/octet-stream"
            | "binary/octet-stream"
            | "application/unknown"
            | "video/mp2t"
            | "video/vnd.dlna.mpeg-tts"
    );
    mime_type == "image/svg+xml" || (generic && has_svg_name(name))
}

fn has_svg_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".svg")
}

/// The attachment under its new id, and the name it is stored under.
fn renamed(attachment: &ChatAttachment, id: &str) -> Option<(ChatAttachment, String)> {
    match attachment {
        ChatAttachment::Image(image) => {
            let mut image = image.clone();
            id.clone_into(&mut image.id);
            image.mime_type = image.mime_type.to_lowercase();
            let stored = format!("{id}{}", image_extension(&image.mime_type, &image.name));
            Some((ChatAttachment::Image(image), stored))
        }
        ChatAttachment::File(file) => {
            let mut file = file.clone();
            id.clone_into(&mut file.id);
            if is_svg(&file.name, &file.mime_type) && !has_svg_name(&file.name) {
                file.name.push_str(".svg");
            }
            file.mime_type = file.mime_type.to_lowercase();
            let stored = format!("{id}{}", file_extension(&file.name));
            Some((ChatAttachment::File(file), stored))
        }
        ChatAttachment::Unknown(_) => None,
    }
}

fn claim_one(
    store: &Attachments,
    thread_id: &str,
    attachment: &ChatAttachment,
    copied: &mut Vec<String>,
) -> Result<ChatAttachment, ClaimError> {
    let old = parts(attachment);
    let refused = |reason: &str| {
        ClaimError(format!(
            "Attachment '{}' cannot be sent: {reason}.",
            old.name
        ))
    };
    let claim = store
        .plan_claim(thread_id, old.id)
        .map_err(|error| refused(&error.to_string()))?;
    let size = fs::metadata(&claim.current_path)
        .map_err(|_| refused("attachment not found"))?
        .len();
    if size != old.size {
        return Err(refused("stored size does not match"));
    }
    let (claimed, _) = renamed(attachment, &claim.id)
        .filter(|(_, stored)| store.path_of(stored).as_ref() == Some(&claim.final_path))
        .ok_or_else(|| refused("attachment type does not match the upload"))?;
    copied.push(claim.final_path.clone());
    fs::copy(&claim.current_path, &claim.final_path).map_err(|error| {
        tracing::error!(%error, id = old.id, "could not copy an attachment");
        ClaimError(format!(
            "Failed to claim attachment '{}' for this thread.",
            old.name
        ))
    })?;
    // Text extracted from the document earlier. It can be extracted again.
    let texts = Attachments::storage_paths(&claim.current_path)
        .into_iter()
        .zip(Attachments::storage_paths(&claim.final_path))
        .skip(1);
    for (from, to) in texts {
        if fs::exists(&from).unwrap_or(false) && fs::copy(&from, &to).is_err() {
            let _ = fs::remove_file(&to);
        }
    }
    extract_text(&claim.final_path);
    Ok(claimed)
}

/// Writes the text of an Office document beside it, where the prompt looks for it.
fn extract_text(path: &str) {
    let Some(target) = extracted_text_path(path).filter(|target| !target.exists()) else {
        return;
    };
    let document = Path::new(path);
    if let Some(format) = Format::of(document)
        && let Err(error) = vanish_office::write_text(document, format, &target)
    {
        tracing::warn!(%error, ?format, "an attachment has no text for the agent");
    }
}

/// Where the text of a document is once it was extracted.
#[must_use]
pub fn extracted_text_path(path: &str) -> Option<PathBuf> {
    Format::of(Path::new(path))?;
    Attachments::storage_paths(path)
        .into_iter()
        .nth(1)
        .map(PathBuf::from)
}

/// Copies each pending upload into the thread. The upload stays, for a retry, until it is swept.
pub(crate) fn claim(
    store: &Attachments,
    thread_id: &str,
    attachments: &[ChatAttachment],
) -> Result<Claimed, ClaimError> {
    check_limits(attachments)?;
    let mut claimed = Claimed::default();
    for attachment in attachments {
        let pending = id_thread_segment(parts(attachment).id).as_deref() == Some(PENDING);
        let taken = if pending {
            claim_one(store, thread_id, attachment, &mut claimed.paths)
        } else {
            Ok(attachment.clone())
        };
        match taken {
            Ok(attachment) => claimed.attachments.push(attachment),
            Err(error) => {
                release(&claimed.paths);
                return Err(error);
            }
        }
    }
    Ok(claimed)
}

/// Stores a file that came along with a chat from another computer. The same file for the same
/// chat gets the same id each time.
pub(crate) fn receive(
    store: &Attachments,
    thread_id: &str,
    attachment: &ChatAttachment,
    from: &Path,
) -> io::Result<Option<ChatAttachment>> {
    let Some(id) = deterministic_attachment_id(thread_id, parts(attachment).id) else {
        return Ok(None);
    };
    let Some((named, _)) = renamed(attachment, &id) else {
        return Ok(None);
    };
    let id = match &named {
        ChatAttachment::File(file) => {
            format!("{id}{}", file_extension(&file.name).replace('.', "-"))
        }
        _ => id,
    };
    let Some((taken, stored)) = renamed(&named, &id) else {
        return Ok(None);
    };
    place(store, &stored, |part| fs::copy(from, part).map(drop))?;
    Ok(Some(taken))
}

pub(crate) fn release(paths: &[String]) {
    for path in paths {
        if let Err(error) = Attachments::remove_files(path) {
            tracing::warn!(%error, path, "could not remove a copied attachment");
        }
    }
}

pub(crate) fn remove(store: &Attachments, ids: &[String]) -> io::Result<()> {
    for id in ids {
        // Extracted text may be left of a file that is gone.
        let path = store.find(id).or_else(|| {
            let extension = id_extension(id)?;
            store.path_of(&format!("{id}.{extension}"))
        });
        if let Some(path) = path {
            Attachments::remove_files(&path)?;
        }
    }
    Ok(())
}

fn error(message: String, cause: Option<Value>) -> PersistChatAttachmentsError {
    PersistChatAttachmentsError {
        tag: Default::default(),
        message,
        cause,
    }
}

fn persist_one(
    store: &Attachments,
    input: &PersistChatAttachmentsInput,
    index: usize,
    image: &UploadChatImageAttachment,
) -> Result<ChatAttachment, PersistChatAttachmentsError> {
    let name = &image.name;
    let (_, base64) = parse_base64_data_url(&image.data_url)
        .filter(|(mime_type, _)| *mime_type == image.mime_type.to_lowercase())
        .ok_or_else(|| {
            error(
                format!("Attachment {name} has an invalid image payload."),
                None,
            )
        })?;
    let bytes = LENIENT.decode(base64).map_err(|cause| {
        error(
            format!("Attachment {name} is not valid base64."),
            Some(cause.to_string().into()),
        )
    })?;
    if bytes.len() as u64 != image.size_bytes {
        return Err(error(
            format!("Attachment {name} size does not match its payload."),
            None,
        ));
    }
    let key = chat_stable_key(input.message_id.as_str(), index, &bytes);
    let id = deterministic_attachment_id(input.thread_id.as_str(), &key).ok_or_else(|| {
        error(
            "Could not allocate an attachment identifier.".to_owned(),
            None,
        )
    })?;
    let stored = format!("{id}{}", image_extension(&image.mime_type, name));
    write(store, &stored, &bytes).map_err(|cause| {
        error(
            format!("Could not persist attachment {name}."),
            Some(cause.to_string().into()),
        )
    })?;
    Ok(ChatAttachment::Image(Box::new(ChatImageAttachment {
        r#type: Default::default(),
        id,
        name: name.clone(),
        mime_type: image.mime_type.clone(),
        size_bytes: image.size_bytes,
        source: None,
    })))
}

fn write(store: &Attachments, name: &str, bytes: &[u8]) -> io::Result<()> {
    place(store, name, |part| fs::write(part, bytes))
}

/// The same bytes always get the same name, so replacing the file changes nothing.
fn place(
    store: &Attachments,
    name: &str,
    fill: impl FnOnce(&str) -> io::Result<()>,
) -> io::Result<()> {
    let inside = |name: &str| {
        store
            .path_of(name)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidFilename))
    };
    let path = inside(name)?;
    let part = inside(&format!("{name}.{}.part", Uuid::new_v4()))?;
    if let Some(folder) = Path::new(&path).parent() {
        fs::create_dir_all(folder)?;
    }
    fill(&part)
        .and_then(|()| fs::rename(&part, &path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&part);
        })
}

/// Stores what the server made for a thread, all or nothing: extension and content. The ids name
/// nothing yet; an id with the extension in it marks a file that is no picture.
pub(crate) fn store(
    store: &Attachments,
    thread_id: &str,
    files: &[(&str, Vec<u8>)],
) -> io::Result<Vec<String>> {
    let mut ids = Vec::with_capacity(files.len());
    for (extension, bytes) in files {
        let marked = (*extension != "png").then_some(*extension);
        let stored = new_attachment_id(thread_id, marked)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidFilename))
            .and_then(|id| write(store, &format!("{id}.{extension}"), bytes).map(|()| id));
        match stored {
            Ok(id) => ids.push(id),
            Err(error) => {
                if let Err(error) = remove(store, &ids) {
                    tracing::warn!(%error, "could not remove files that were stored in part");
                }
                return Err(error);
            }
        }
    }
    Ok(ids)
}

pub(crate) fn persist(
    store: &Attachments,
    input: &PersistChatAttachmentsInput,
) -> Result<Vec<ChatAttachment>, PersistChatAttachmentsError> {
    input
        .attachments
        .iter()
        .enumerate()
        .map(|(index, image)| persist_one(store, input, index, image))
        .collect()
}
