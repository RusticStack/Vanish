//! Where attachments live: ids, paths, uploads and their expiry.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::paths;
use crate::signer::Signer;

pub const UPLOAD_ROUTE_PREFIX: &str = "/api/attachments/upload";
const UPLOAD_URL_TTL_MS: u64 = 10 * 60_000;
/// Uploads past this size need free space for two copies and a reserve.
const LARGE_UPLOAD_BYTES: u64 = 50 * 1024 * 1024;
const FREE_SPACE_RESERVE: u64 = 1024 * 1024 * 1024;
const PENDING_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const PARTIAL_MAX_AGE: Duration = Duration::from_secs(60 * 60);
const SWEEP_INTERVAL_MS: u64 = 15 * 60_000;
const PENDING: &str = "pending";
const SEGMENT_MAX: usize = 80;

const IMAGE_EXTENSIONS: &[&str] = &[
    ".avif", ".bmp", ".gif", ".heic", ".heif", ".ico", ".jpeg", ".jpg", ".png", ".svg", ".tiff",
    ".webp",
];
const TEXT_VERSIONS: &[(&str, u32)] = &[
    (".docx", 37),
    (".pptx", 30),
    (".xlsx", 9),
    (".epub", 27),
    (".ipynb", 12),
    (".odp", 13),
    (".ods", 8),
    (".odt", 25),
    (".rtf", 21),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AttachmentType {
    #[default]
    Image,
    File,
}

/// The parts of a parsed attachment id.
struct Id<'a> {
    segment: &'a str,
    uuid: &'a str,
    extension: Option<&'a str>,
}

fn is_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.starts_with('-')
        && !segment.ends_with('-')
        && !segment.contains("--")
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// `segment-uuid[-extension]`, and nothing that could name a path.
fn parse_id(id: &str) -> Option<Id<'_>> {
    if !id.is_ascii() || id.contains(['/', '\\', '.', '\0', ':']) {
        return None;
    }
    let at_end = |length: usize| {
        let start = id.len().checked_sub(length)?;
        let uuid = &id[start..];
        let segment = id[..start].strip_suffix('-')?;
        (is_uuid(uuid) && is_segment(segment)).then_some((segment, uuid))
    };
    if let Some((segment, uuid)) = at_end(36) {
        return Some(Id {
            segment,
            uuid,
            extension: None,
        });
    }
    let (stem, extension) = id.rsplit_once('-')?;
    if !(1..=10).contains(&extension.len()) || !extension.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return None;
    }
    let start = stem.len().checked_sub(36)?;
    let uuid = &stem[start..];
    let segment = stem[..start].strip_suffix('-')?;
    (is_uuid(uuid) && is_segment(segment)).then_some(Id {
        segment,
        uuid,
        extension: Some(extension),
    })
}

/// The extension a generic file's id and name carry, if the id has one.
#[must_use]
pub fn id_extension(id: &str) -> Option<String> {
    parse_id(id)?.extension.map(str::to_ascii_lowercase)
}

#[must_use]
pub fn id_uuid(id: &str) -> Option<String> {
    parse_id(id).map(|id| id.uuid.to_ascii_lowercase())
}

#[must_use]
pub fn id_thread_segment(id: &str) -> Option<String> {
    parse_id(id).map(|id| id.segment.to_ascii_lowercase())
}

/// A thread id as the start of its attachments' names.
#[must_use]
pub fn thread_segment(thread_id: &str) -> Option<String> {
    let mut segment = String::new();
    for c in thread_id.trim().to_lowercase().chars() {
        let c = if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            c
        } else {
            '-'
        };
        if !(c == '-' && segment.ends_with('-')) {
            segment.push(c);
        }
    }
    let segment: String = segment
        .trim_matches(['-', '_'])
        .chars()
        .take(SEGMENT_MAX)
        .collect();
    let segment = segment.trim_end_matches(['-', '_']);
    match segment {
        "" => None,
        PENDING => Some("_pending".to_owned()),
        other => Some(other.to_owned()),
    }
}

/// The extension a generic file is stored under.
#[must_use]
pub fn file_extension(file_name: &str) -> String {
    let extension = crate::media::extension(file_name);
    let safe = (2..=11).contains(&extension.len())
        && extension != ".part"
        && extension[1..].bytes().all(|b| b.is_ascii_alphanumeric());
    if safe { extension } else { ".bin".to_owned() }
}

/// The extension an image is stored under, from its type or else its name.
#[must_use]
pub fn image_extension(mime_type: &str, file_name: &str) -> String {
    let known = match mime_type.to_ascii_lowercase().as_str() {
        "image/avif" => Some(".avif"),
        "image/bmp" => Some(".bmp"),
        "image/gif" => Some(".gif"),
        "image/heic" => Some(".heic"),
        "image/heif" => Some(".heif"),
        "image/jpeg" | "image/jpg" => Some(".jpg"),
        "image/png" => Some(".png"),
        "image/svg+xml" => Some(".svg"),
        "image/tiff" => Some(".tiff"),
        "image/webp" => Some(".webp"),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some(".ico"),
        _ => None,
    };
    if let Some(known) = known {
        return known.to_owned();
    }
    let name = file_name.trim();
    let from_name = name
        .rfind('.')
        .map(|at| name[at..].to_ascii_lowercase())
        .filter(|extension| IMAGE_EXTENSIONS.contains(&extension.as_str()));
    from_name.unwrap_or_else(|| ".bin".to_owned())
}

/// The type and payload of a base64 `data:` URL.
#[must_use]
pub fn parse_base64_data_url(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    if !url.get(..5)?.eq_ignore_ascii_case("data:") {
        return None;
    }
    let (header, payload) = url[5..].split_once(',')?;
    if header.split(';').next()?.trim().is_empty() {
        return None;
    }
    let parts: Vec<&str> = header
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() < 2 || !parts.last()?.eq_ignore_ascii_case("base64") {
        return None;
    }
    let mime_type = parts[0].to_ascii_lowercase();
    if mime_type.contains('=') {
        return None;
    }
    let base64: String = payload
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c'))
        .collect();
    let body = base64.trim_end_matches('=');
    (!base64.is_empty()
        && base64.len().is_multiple_of(4)
        && base64.len() - body.len() <= 2
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/'))
    .then_some((mime_type, base64))
}

fn formatted_uuid(hex: &str) -> String {
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn with_suffix(segment: &str, uuid: &str, extension: Option<&str>) -> String {
    let Some(extension) = extension.filter(|e| !e.is_empty()) else {
        return format!("{segment}-{uuid}");
    };
    let extension = extension
        .strip_prefix('.')
        .unwrap_or(extension)
        .to_lowercase();
    if (1..=10).contains(&extension.len()) && extension.bytes().all(|b| b.is_ascii_alphanumeric()) {
        format!("{segment}-{uuid}-{extension}")
    } else {
        format!("{segment}-{uuid}-bin")
    }
}

#[must_use]
pub fn new_attachment_id(thread_id: &str, extension: Option<&str>) -> Option<String> {
    Some(with_suffix(
        &thread_segment(thread_id)?,
        &Uuid::new_v4().to_string(),
        extension,
    ))
}

/// The same id for the same thread and content, so a replayed message keeps its files.
#[must_use]
pub fn deterministic_attachment_id(thread_id: &str, stable_key: &str) -> Option<String> {
    let segment = thread_segment(thread_id)?;
    let json = serde_json::to_string(&[thread_id, stable_key]).ok()?;
    let digest = hex(&Sha256::digest(json.as_bytes()));
    Some(format!("{segment}-{}", formatted_uuid(&digest)))
}

#[must_use]
pub fn chat_stable_key(message_id: &str, index: usize, bytes: &[u8]) -> String {
    format!("{message_id}:{index}:{}", hex(&Sha256::digest(bytes)))
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ClaimError {
    #[error("invalid attachment id")]
    InvalidAttachmentId,
    #[error("invalid thread id")]
    InvalidThreadId,
    #[error("attachment must be a pending upload")]
    NotPending,
    #[error("attachment not found (removed or expired)")]
    NotFound,
    #[error("failed to resolve attachment path")]
    Unresolved,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Claim {
    pub id: String,
    pub current_path: String,
    pub final_path: String,
}

#[derive(Debug, thiserror::Error)]
#[error("{detail}")]
pub struct UploadError {
    /// The HTTP status to answer with.
    pub status: u16,
    pub detail: String,
}

impl UploadError {
    fn new(status: u16, detail: impl Into<String>) -> Self {
        Self {
            status,
            detail: detail.into(),
        }
    }
}

const UPLOAD_KIND: &str = "attachment-upload";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadClaims {
    pub version: u8,
    pub kind: String,
    #[serde(default, rename = "type")]
    pub attachment_type: AttachmentType,
    pub attachment_id: String,
    pub name: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub expires_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadUrl {
    pub attachment_id: String,
    pub relative_url: String,
    pub expires_at: u64,
}

/// The attachments folder.
pub struct Attachments {
    directory: String,
    swept_at: Mutex<Option<u64>>,
    /// Bytes promised to large uploads still being written.
    reserved: Mutex<HashMap<String, u64>>,
}

impl Attachments {
    pub fn new(directory: &str) -> io::Result<Self> {
        Ok(Self {
            directory: paths::absolute(directory)?,
            swept_at: Mutex::default(),
            reserved: Mutex::default(),
        })
    }

    /// The absolute path of a name strictly inside the folder.
    #[must_use]
    pub fn path_of(&self, relative: &str) -> Option<String> {
        if relative.contains('\0')
            || paths::is_absolute(relative)
            || paths::has_unsafe_name(relative)
        {
            return None;
        }
        let path = paths::resolve(&self.directory, relative);
        paths::relative_within(&self.directory, &path)
            .is_some_and(|below| !below.is_empty())
            .then_some(path)
    }

    /// The stored file of an id, if there is one.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<String> {
        let parsed = parse_id(id)?;
        let existing = |name: String| self.path_of(&name).filter(|path| Path::new(path).exists());
        match parsed.extension {
            Some(extension) => existing(format!("{id}.{}", extension.to_ascii_lowercase())),
            None => IMAGE_EXTENSIONS
                .iter()
                .chain(&[".bin"])
                .find_map(|extension| existing(format!("{id}{extension}"))),
        }
    }

    /// Where a pending upload goes when a message of `thread_id` takes it. The caller
    /// renames `current_path` to `final_path`.
    pub fn plan_claim(&self, thread_id: &str, id: &str) -> Result<Claim, ClaimError> {
        let parsed = parse_id(id).ok_or(ClaimError::InvalidAttachmentId)?;
        let segment = thread_segment(thread_id).ok_or(ClaimError::InvalidThreadId)?;
        if !parsed.segment.eq_ignore_ascii_case(PENDING) {
            return Err(ClaimError::NotPending);
        }
        let current_path = self.find(id).ok_or(ClaimError::NotFound)?;
        let extension = parsed.extension.map(str::to_ascii_lowercase);
        let final_id = with_suffix(&segment, &Uuid::new_v4().to_string(), extension.as_deref());
        let final_path = self
            .path_of(&format!(
                "{final_id}{}",
                crate::media::extension(&current_path)
            ))
            .ok_or(ClaimError::Unresolved)?;
        Ok(Claim {
            id: final_id,
            current_path,
            final_path,
        })
    }

    /// A stored attachment and the text once extracted from it.
    #[must_use]
    pub fn storage_paths(path: &str) -> Vec<String> {
        let mut stored = vec![path.to_owned()];
        let extension = crate::media::extension(path);
        if let Some((_, version)) = TEXT_VERSIONS.iter().find(|(e, _)| *e == extension) {
            let base = format!("{}{extension}", &path[..path.len() - extension.len()]);
            stored.extend((2..=*version).rev().map(|v| format!("{base}-v{v}.txt")));
        }
        stored.push(format!("{path}.txt"));
        stored
    }

    pub fn remove_files(path: &str) -> io::Result<()> {
        for stored in Self::storage_paths(path) {
            match fs::remove_file(stored) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn delete_pending(&self, id: &str) {
        if id_thread_segment(id).as_deref() != Some(PENDING) {
            return;
        }
        if let Some(path) = self.find(id)
            && let Err(error) = Self::remove_files(&path)
        {
            tracing::warn!(%error, id, "could not remove a pending attachment");
        }
    }

    /// Removes abandoned uploads. Returns how many files went.
    pub fn sweep(&self, now: SystemTime) -> usize {
        let Ok(listing) = fs::read_dir(&self.directory) else {
            return 0;
        };
        let mut deleted = 0;
        for entry in listing.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let partial = name.ends_with(".part");
            if !partial {
                // A text sidecar is named for the whole stored file.
                let stored = name
                    .strip_suffix(".txt")
                    .filter(|rest| rest.contains('.'))
                    .unwrap_or(&name);
                let pending = stored
                    .rfind('.')
                    .filter(|&at| at > 0)
                    .and_then(|at| id_thread_segment(&stored[..at]))
                    .is_some_and(|segment| segment == PENDING);
                if !pending {
                    continue;
                }
            }
            let max_age = if partial {
                PARTIAL_MAX_AGE
            } else {
                PENDING_MAX_AGE
            };
            let old = fs::metadata(entry.path())
                .and_then(|info| info.modified())
                .is_ok_and(|modified| now.duration_since(modified).is_ok_and(|age| age > max_age));
            if old && fs::remove_file(entry.path()).is_ok() {
                deleted += 1;
            }
        }
        deleted
    }

    /// A signed URL for one upload. Also sweeps, at most every 15 minutes.
    pub fn issue_upload_url(
        &self,
        signer: &Signer,
        attachment_type: AttachmentType,
        name: &str,
        mime_type: &str,
        size_bytes: u64,
        now_ms: u64,
    ) -> Option<UploadUrl> {
        {
            let mut swept = self.swept_at.lock().unwrap_or_else(PoisonError::into_inner);
            if swept.is_none_or(|at| now_ms.saturating_sub(at) >= SWEEP_INTERVAL_MS) {
                *swept = Some(now_ms);
                self.sweep(SystemTime::now());
            }
        }
        let mime = mime_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let lower = name.to_lowercase();
        let svg = mime == "image/svg+xml"
            || (matches!(
                mime.as_str(),
                "" | "application/octet-stream"
                    | "binary/octet-stream"
                    | "application/unknown"
                    | "video/mp2t"
                    | "video/vnd.dlna.mpeg-tts"
            ) && lower.ends_with(".svg"));
        let name = if attachment_type == AttachmentType::File && svg && !lower.ends_with(".svg") {
            format!("{name}.svg")
        } else {
            name.to_owned()
        };
        let extension = (attachment_type == AttachmentType::File).then(|| file_extension(&name));
        let attachment_id = with_suffix(PENDING, &Uuid::new_v4().to_string(), extension.as_deref());
        let expires_at = now_ms + UPLOAD_URL_TTL_MS;
        let token = signer.token(&UploadClaims {
            version: 1,
            kind: UPLOAD_KIND.to_owned(),
            attachment_type,
            attachment_id: attachment_id.clone(),
            name,
            mime_type: mime_type.to_owned(),
            size_bytes,
            expires_at,
        })?;
        Some(UploadUrl {
            attachment_id,
            relative_url: format!("{UPLOAD_ROUTE_PREFIX}/{token}"),
            expires_at,
        })
    }

    /// Streams an upload body into place. A second upload of the same bytes succeeds.
    pub fn store(&self, claims: &UploadClaims, body: &mut dyn Read) -> Result<(), UploadError> {
        let extension = match claims.attachment_type {
            AttachmentType::File => file_extension(&claims.name),
            AttachmentType::Image => image_extension(&claims.mime_type, &claims.name),
        };
        let relative = format!("{}{extension}", claims.attachment_id);
        let paths = parse_id(&claims.attachment_id).and_then(|_| {
            Some((
                self.path_of(&relative)?,
                self.path_of(&format!("{relative}.{}.part", Uuid::new_v4()))?,
            ))
        });
        let Some((final_path, part_path)) = paths else {
            return Err(UploadError::new(500, "Failed to resolve attachment path."));
        };
        let failed = |error: io::Error| {
            tracing::error!(%error, id = claims.attachment_id, "failed to persist an upload");
            UploadError::new(500, "Failed to persist upload.")
        };
        fs::create_dir_all(&self.directory).map_err(failed)?;
        let _space = self.reserve(claims.size_bytes)?;
        let result = write_part(&part_path, body, claims.size_bytes)
            .map_err(failed)
            .and_then(|received| {
                if received != claims.size_bytes {
                    return Err(UploadError::new(
                        400,
                        format!("Body was {received} bytes, expected {}.", claims.size_bytes),
                    ));
                }
                publish(&part_path, &final_path, received).map_err(failed)?
            });
        let _ = fs::remove_file(&part_path);
        result
    }

    fn reserve(&self, size: u64) -> Result<Reservation<'_>, UploadError> {
        let claim = if size > LARGE_UPLOAD_BYTES {
            size.saturating_mul(2)
        } else {
            0
        };
        if claim > 0 {
            let free = fs4::available_space(&self.directory).unwrap_or(u64::MAX);
            let mut reserved = self.reserved.lock().unwrap_or_else(PoisonError::into_inner);
            let held = reserved.entry(self.directory.clone()).or_default();
            if free
                < FREE_SPACE_RESERVE
                    .saturating_add(*held)
                    .saturating_add(claim)
            {
                return Err(UploadError::new(
                    507,
                    "Not enough disk space for this file.",
                ));
            }
            *held += claim;
        }
        Ok(Reservation {
            attachments: self,
            claim,
        })
    }
}

struct Reservation<'a> {
    attachments: &'a Attachments,
    claim: u64,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut reserved = self
            .attachments
            .reserved
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = reserved.get_mut(&self.attachments.directory) {
            *held -= self.claim;
        }
    }
}

/// Writes at most one byte past `expected`, which is enough to tell the body is too long.
fn write_part(path: &str, body: &mut dyn Read, expected: u64) -> io::Result<u64> {
    let mut file = File::create_new(path)?;
    let received = io::copy(&mut body.take(expected.saturating_add(1)), &mut file)?;
    file.flush()?;
    Ok(received)
}

pub(crate) fn digest(path: &str) -> io::Result<Vec<u8>> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hasher.finalize().to_vec());
        }
        hasher.update(&buffer[..read]);
    }
}

/// Puts the part in place without replacing what is there.
fn publish(part: &str, target: &str, size: u64) -> io::Result<Result<(), UploadError>> {
    let exists = |error: &io::Error| error.kind() == io::ErrorKind::AlreadyExists;
    let linked = match fs::hard_link(part, target) {
        Ok(()) => true,
        Err(error) if exists(&error) => false,
        // A file system without hard links.
        Err(_) => match File::create_new(target) {
            Ok(mut file) => {
                io::copy(&mut File::open(part)?, &mut file)?;
                true
            }
            Err(error) if exists(&error) => false,
            Err(error) => return Err(error),
        },
    };
    if !linked && (fs::metadata(target)?.len() != size || digest(part)? != digest(target)?) {
        return Ok(Err(UploadError::new(409, "Attachment already uploaded.")));
    }
    Ok(Ok(()))
}

/// The claims of an upload token still in date.
#[must_use]
pub fn upload_claims(signer: &Signer, token: &str, now_ms: u64) -> Option<UploadClaims> {
    signer.claims::<UploadClaims>(token).filter(|claims| {
        claims.version == 1 && claims.kind == UPLOAD_KIND && claims.expires_at > now_ms
    })
}
