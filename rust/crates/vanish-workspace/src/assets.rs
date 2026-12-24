//! Signed, expiring URLs for files a client may fetch, and what each one resolves to.
//! A URL names what was checked when it was made, and resolving checks it again.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::attachments::{Attachments, digest, id_extension};
use crate::blocking;
use crate::dimensions::image_dimensions;
use crate::favicon::{FALLBACK_MARKER, Favicons};
use crate::media::{self, extension, is_project_icon_path, preview_mime_type};
use crate::paths::{self, ServerPaths};
use crate::root::{normalize_root, resolve_within};
use crate::signer::Signer;

pub const ROUTE_PREFIX: &str = "/api/assets";
const TOKEN_TTL_MS: u64 = 60 * 60 * 1000;
const BUCKET_MS: u64 = 30 * 60 * 1000;
const HEADER_BYTES: u64 = 256 * 1024;

/// What a preview page may load from beside it.
const DEPENDENCY_EXTENSIONS: &[&str] = &[
    ".htm", ".html", ".pdf", ".avif", ".gif", ".ico", ".jpeg", ".jpg", ".png", ".svg", ".webp",
    ".m4v", ".mp4", ".ogv", ".webm", ".aac", ".flac", ".m4a", ".mp3", ".oga", ".ogg", ".opus",
    ".wav", ".css", ".js", ".mjs", ".otf", ".ttf", ".woff", ".woff2",
];

#[derive(Debug, Clone)]
pub enum Resource {
    /// Any media file on the host, named absolutely or from the workspace.
    MediaFile {
        path: String,
        download: bool,
    },
    WorkspaceFile {
        path: String,
    },
    DraftWorkspaceFile {
        cwd: String,
        path: String,
        download: bool,
    },
    Attachment {
        attachment_id: String,
        inline: bool,
        file_name: Option<String>,
        mime_type: Option<String>,
        mcp_app: bool,
        mcp_app_document_id: Option<String>,
    },
    ProjectFavicon {
        cwd: String,
    },
}

/// What the server knows about the request beyond the client's words.
#[derive(Debug, Clone, Default)]
pub struct IssueContext {
    /// The thread's or project's folder.
    pub workspace_root: Option<String>,
    pub project_favicon_path: Option<String>,
    /// The project is still being cloned: no icon yet.
    pub checkout_pending: bool,
    /// The clone just finished: a remembered "no icon" is stale.
    pub checkout_cloned: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    #[error("Workspace context was not found.")]
    ContextNotFound,
    #[error("Failed to normalize the workspace root.")]
    RootNormalization,
    #[error("Workspace file path must be relative to the project root.")]
    PathValidation,
    #[error("Only images, videos, audio, HTML, and PDF files can be previewed.")]
    MediaPreviewType,
    #[error("Only browser documents and images can be previewed.")]
    WorkspacePreviewType,
    #[error("Failed to inspect the media file.")]
    MediaInspection,
    #[error("Media file was not found.")]
    MediaNotFound { checked_path: String },
    #[error("Failed to inspect the workspace asset.")]
    Inspection,
    #[error("Workspace asset was not found.")]
    NotFound { checked_path: Option<String> },
    #[error("Failed to resolve workspace.")]
    Resolution,
    #[error("Attachment was not found.")]
    AttachmentNotFound,
    #[error("Failed to resolve project favicon.")]
    FaviconResolution,
    #[error("Failed to inspect the project favicon.")]
    FaviconInspection,
    #[error("Project favicon was not found.")]
    FaviconNotFound,
    #[error("Failed to load the asset signing key.")]
    Signing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ImageDimensions {
    pub width: usize,
    pub height: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssuedUrl {
    pub relative_url: String,
    pub expires_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_dimensions: Option<ImageDimensions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_app_document_proof: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
enum Claims {
    WorkspaceFile {
        workspace_root: String,
        base_relative_path: String,
        entry_file_name: String,
        expires_at: u64,
    },
    WorkspaceFileExact {
        workspace_root: String,
        relative_path: String,
        expires_at: u64,
    },
    MediaFileExact {
        file_path: String,
        download: bool,
        identity: String,
        expires_at: u64,
    },
    Attachment {
        attachment_id: String,
        download: bool,
        file_name: Option<String>,
        mime_type: Option<String>,
        mcp_app: bool,
        mcp_app_document_id: Option<String>,
        expires_at: u64,
    },
    ProjectFavicon {
        workspace_root: String,
        relative_path: Option<String>,
        expires_at: u64,
    },
    ProjectFaviconExternal {
        file_path: String,
        expires_at: u64,
    },
}

impl Claims {
    fn expires_at(&self) -> u64 {
        match self {
            Self::WorkspaceFile { expires_at, .. }
            | Self::WorkspaceFileExact { expires_at, .. }
            | Self::MediaFileExact { expires_at, .. }
            | Self::Attachment { expires_at, .. }
            | Self::ProjectFavicon { expires_at, .. }
            | Self::ProjectFaviconExternal { expires_at, .. } => *expires_at,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderIntent {
    McpApp,
    FilePreview,
}

#[derive(Debug, Default)]
pub struct ResolvedAsset {
    pub path: String,
    pub download: bool,
    pub file_name: Option<String>,
    pub mime_type: Option<String>,
    /// Serve from this when present: it is the file that was checked.
    pub file: Option<File>,
    pub render_intent: Option<RenderIntent>,
    pub mcp_app_document_proof: Option<String>,
}

struct Issued {
    claims: Claims,
    file_name: String,
    dimensions: Option<ImageDimensions>,
    revision: Option<String>,
    source_path: Option<String>,
}

impl Issued {
    fn new(claims: Claims, file_name: impl Into<String>) -> Self {
        Self {
            claims,
            file_name: file_name.into(),
            dimensions: None,
            revision: None,
            source_path: None,
        }
    }
}

fn dimensions_of(file: &mut File, path: &str) -> Option<ImageDimensions> {
    if !matches!(
        extension(path).as_str(),
        ".png" | ".jpg" | ".jpeg" | ".gif" | ".webp"
    ) {
        return None;
    }
    let mut header = Vec::new();
    file.take(HEADER_BYTES).read_to_end(&mut header).ok()?;
    image_dimensions(&header).map(|(width, height)| ImageDimensions { width, height })
}

/// The pixel size of an image on this computer, from its first bytes. The caller refuses paths that
/// lead to another one.
#[must_use]
pub fn image_size(path: &str) -> Option<ImageDimensions> {
    let path = paths::real_path(&paths::to_host_path(path)).ok()?;
    dimensions_of(&mut open_media(&path)?.file, &path)
}

struct Media {
    file: File,
    identity: String,
}

/// Opens a file only if the path names it directly, and tells which file it is.
fn open_media(path: &str) -> Option<Media> {
    let direct = |path: &str| fs::symlink_metadata(path).is_ok_and(|info| info.is_file());
    if !direct(path) {
        return None;
    }
    let file = File::open(path).ok()?;
    let opened = same_file::Handle::from_file(file.try_clone().ok()?).ok()?;
    if !file.metadata().ok()?.is_file()
        || same_file::Handle::from_path(path).ok()? != opened
        || paths::real_path(path).ok()? != path
        || !direct(path)
    {
        return None;
    }
    let identity = match file_id::get_file_id(path).ok()? {
        file_id::FileId::Inode {
            device_id,
            inode_number,
        } => format!("{device_id}:{inode_number}"),
        file_id::FileId::LowRes {
            volume_serial_number,
            file_index,
        } => format!("{volume_serial_number}:{file_index}"),
        file_id::FileId::HighRes {
            volume_serial_number,
            file_id,
        } => format!("{volume_serial_number}:{file_id}"),
    };
    Some(Media { file, identity })
}

/// Changes whenever the file behind a media URL does.
fn media_revision(media: &Media) -> Option<String> {
    let info = media.file.metadata().ok()?;
    let modified = info
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        format!("{}.{}", info.ctime(), info.ctime_nsec())
    };
    #[cfg(windows)]
    let changed = {
        use std::os::windows::fs::MetadataExt;
        info.last_write_time().to_string()
    };
    Some(format!(
        "{}:{}:{}:{changed}",
        media.identity,
        info.len(),
        modified.as_nanos()
    ))
}

fn is_dependency_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\0')
        && !path.split(['/', '\\']).any(|part| part.starts_with('.'))
        && DEPENDENCY_EXTENSIONS.contains(&extension(path).as_str())
}

/// `encodeURIComponent`.
pub(crate) fn encode_component(value: &str, keep: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || keep.as_bytes().contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

const URI_COMPONENT_KEEP: &str = "-_.!~*'()";

pub(crate) fn decode_component(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let high = char::from(bytes.next()?).to_digit(16)?;
        let low = char::from(bytes.next()?).to_digit(16)?;
        out.push((high * 16 + low) as u8);
    }
    String::from_utf8(out).ok()
}

#[derive(Clone)]
pub struct Assets {
    signer: Signer,
    server: ServerPaths,
    attachments: Arc<Attachments>,
    favicons: Arc<Favicons>,
}

impl Assets {
    #[must_use]
    pub fn new(
        signer: Signer,
        server: ServerPaths,
        attachments: Arc<Attachments>,
        favicons: Arc<Favicons>,
    ) -> Self {
        Self {
            signer,
            server,
            attachments,
            favicons,
        }
    }

    /// The real path of a regular file the server does not keep for itself.
    fn canonical_file(&self, path: &str) -> Option<String> {
        let real = paths::real_path(path).ok()?;
        (fs::metadata(&real).ok()?.is_file() && !self.server.is_internal(&real)).then_some(real)
    }

    /// A file of a workspace that is inside it both as named and as resolved. With a
    /// preview `base`, only the page opened may lie outside its own folder.
    fn workspace_file(
        &self,
        root: &str,
        relative_path: &str,
        base: Option<(&str, bool)>,
    ) -> Option<String> {
        let resolved = resolve_within(root, relative_path).ok()?;
        let real_root = paths::real_path(root).ok()?;
        let real = paths::real_path(&resolved.absolute).ok()?;
        if !paths::is_within_real(&real_root, &real) {
            return None;
        }
        let relative = paths::relative_within(&real_root, &real).filter(|r| !r.is_empty())?;
        if let Some((base, entry)) = base {
            let below = paths::real_path(&paths::resolve(&real_root, base))
                .ok()
                .filter(|base| paths::is_within_real(base, &real))
                .and_then(|base| paths::relative_within(&base, &real));
            if below.is_none() && !entry {
                return None;
            }
            if !is_dependency_path(below.as_deref().unwrap_or(&relative)) {
                return None;
            }
        }
        (fs::metadata(&real).ok()?.is_file() && !self.server.is_internal(&real)).then_some(real)
    }

    fn media_claims(
        &self,
        requested: &str,
        expected: Option<&str>,
        workspace_root: Option<&str>,
        download: bool,
        workspace_resource: bool,
        expires_at: u64,
    ) -> Result<Issued, AssetError> {
        let not_found = || {
            if workspace_resource {
                AssetError::NotFound {
                    checked_path: Some(requested.to_owned()),
                }
            } else {
                AssetError::MediaNotFound {
                    checked_path: requested.to_owned(),
                }
            }
        };
        let inspection = if workspace_resource {
            AssetError::Inspection
        } else {
            AssetError::MediaInspection
        };
        let absolute = paths::absolute(requested).map_err(|_| not_found())?;
        // Only the thread's own network workspace may be reached over the network.
        if paths::is_network_path(requested)
            && !workspace_root.is_some_and(|root| {
                paths::absolute(root).is_ok_and(|root| paths::is_within(&root, &absolute))
            })
        {
            return Err(not_found());
        }
        if paths::has_unsafe_name(absolute.get(2..).unwrap_or_default())
            && !paths::is_network_path(&absolute)
        {
            return Err(not_found());
        }
        let real = self
            .canonical_file(&absolute)
            .filter(|real| expected.is_none_or(|expected| expected == real))
            .ok_or_else(not_found)?;
        if !download && preview_mime_type(&extension(&real)).is_none() {
            return Err(AssetError::MediaPreviewType);
        }
        let mut media = open_media(&real).ok_or_else(not_found)?;
        let revision = media_revision(&media).ok_or(inspection)?;
        let dimensions = dimensions_of(&mut media.file, &real);
        let mut issued = Issued::new(
            Claims::MediaFileExact {
                file_path: real.clone(),
                download,
                identity: media.identity,
                expires_at,
            },
            paths::basename(&real),
        );
        issued.dimensions = dimensions;
        issued.revision = Some(revision);
        Ok(issued)
    }

    fn workspace_claims(
        &self,
        root: &str,
        requested: &str,
        draft_download: Option<bool>,
        expires_at: u64,
    ) -> Result<Issued, AssetError> {
        let relative = if paths::is_absolute(requested) {
            paths::relative_within(root, &paths::resolve(root, requested))
                .ok_or(AssetError::PathValidation)?
        } else {
            requested.to_owned()
        };
        let resolved = resolve_within(root, &relative).map_err(|_| AssetError::PathValidation)?;
        let lower = extension(&resolved.relative);
        let draft_media = draft_download.is_some_and(|download| {
            download
                || preview_mime_type(&lower)
                    .is_some_and(|m| m.starts_with("audio/") || m.starts_with("video/"))
        });
        let download = draft_download == Some(true);
        if !draft_media && !media::is_preview_entry_path(&resolved.relative) {
            return Err(AssetError::WorkspacePreviewType);
        }
        let workspace_resource = true;
        let Some(real) = self.workspace_file(root, &resolved.relative, None) else {
            // A link out of the workspace grants its one target and nothing beside it.
            let linked = self
                .canonical_file(&resolved.absolute)
                .ok_or(AssetError::NotFound { checked_path: None })?;
            return self.media_claims(
                &linked,
                Some(&linked),
                Some(root),
                download,
                workspace_resource,
                expires_at,
            );
        };
        if draft_media {
            return self.media_claims(
                &real,
                Some(&real),
                Some(root),
                download,
                workspace_resource,
                expires_at,
            );
        }
        if !media::is_preview_entry_path(&real) {
            return Err(AssetError::WorkspacePreviewType);
        }
        let workspace_root = paths::real_path(root).map_err(|_| AssetError::Resolution)?;
        let name = paths::basename(&resolved.absolute).to_owned();
        let page = matches!(lower.as_str(), ".html" | ".htm");
        let claims = if page {
            let base = resolved
                .relative
                .rsplit_once('/')
                .map_or(".", |(base, _)| base);
            Claims::WorkspaceFile {
                workspace_root,
                base_relative_path: base.to_owned(),
                entry_file_name: name.clone(),
                expires_at,
            }
        } else {
            Claims::WorkspaceFileExact {
                workspace_root,
                relative_path: resolved.relative.clone(),
                expires_at,
            }
        };
        let mut issued = Issued::new(claims, name);
        issued.dimensions = File::open(&real)
            .ok()
            .and_then(|mut file| dimensions_of(&mut file, &resolved.relative));
        Ok(issued)
    }

    fn favicon_claims(
        &self,
        cwd: &str,
        context: &IssueContext,
        now_ms: u64,
    ) -> Result<Issued, AssetError> {
        let root = normalize_root(cwd, &self.server.home, false)
            .map_err(|_| AssetError::RootNormalization)?;
        let override_path = context.project_favicon_path.as_deref();
        if context.checkout_cloned {
            self.favicons.invalidate(&root);
        }
        let found = if context.checkout_pending {
            None
        } else {
            self.favicons
                .resolve(&root, override_path)
                .map_err(|_| AssetError::FaviconResolution)?
        };
        let external = found.as_deref().is_some_and(|found| {
            override_path.is_some_and(|path| {
                paths::is_absolute(path) && paths::resolve("/", path) == paths::resolve("/", found)
            })
        });
        let relative = found
            .as_deref()
            .filter(|_| !external)
            .and_then(|found| paths::relative_within(&root, found));
        let source = if external {
            found.clone()
        } else {
            relative.clone()
        };
        let expires_at = (now_ms / BUCKET_MS + 2) * BUCKET_MS;
        let real = match &source {
            None => None,
            Some(source) => {
                if !is_project_icon_path(source) {
                    return Err(AssetError::WorkspacePreviewType);
                }
                let real = if external {
                    self.canonical_file(source)
                } else {
                    self.workspace_file(&root, source, None)
                };
                let real = real.ok_or(AssetError::FaviconNotFound)?;
                if !is_project_icon_path(&real) {
                    return Err(AssetError::WorkspacePreviewType);
                }
                Some(real)
            }
        };
        let claims = match (&real, external) {
            (Some(real), true) => Claims::ProjectFaviconExternal {
                file_path: real.clone(),
                expires_at,
            },
            _ => Claims::ProjectFavicon {
                workspace_root: paths::real_path(&root).map_err(|_| AssetError::Resolution)?,
                relative_path: relative,
                expires_at,
            },
        };
        let name = match (&source, &real) {
            (Some(source), Some(real)) => {
                let digest = digest(real).map_err(|_| AssetError::FaviconInspection)?;
                let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
                format!("v{hex}-{}", paths::basename(source))
            }
            _ => FALLBACK_MARKER.to_owned(),
        };
        let mut issued = Issued::new(claims, name);
        issued.source_path = source;
        Ok(issued)
    }

    fn attachment_claims(&self, resource: &Resource, now_ms: u64) -> Result<Issued, AssetError> {
        let Resource::Attachment {
            attachment_id,
            inline,
            file_name,
            mime_type,
            mcp_app,
            mcp_app_document_id,
        } = resource
        else {
            return Err(AssetError::AttachmentNotFound);
        };
        let path = self
            .attachments
            .find(attachment_id)
            .ok_or(AssetError::AttachmentNotFound)?;
        let generic = id_extension(attachment_id);
        let video = mime_type
            .as_deref()
            .and_then(|mime| mime.split(';').next())
            .map(str::trim)
            .filter(|mime| {
                mime.get(..6)
                    .is_some_and(|p| p.eq_ignore_ascii_case("video/"))
                    && mime.len() > 6
            });
        let preview = generic
            .as_deref()
            .filter(|_| *inline)
            .and_then(|extension| preview_mime_type(&format!(".{extension}")));
        let download = generic.is_some() && video.is_none() && preview.is_none();
        let served = preview
            .map(str::to_owned)
            .or_else(|| video.map(str::to_owned))
            .or_else(|| mime_type.clone().filter(|_| download));
        let mcp_app = *mcp_app && preview == Some("text/html");
        let mut expires_at = now_ms + TOKEN_TTL_MS;
        if served.as_deref() == Some("text/html") {
            expires_at = expires_at.div_ceil(BUCKET_MS) * BUCKET_MS;
        }
        let name = file_name
            .clone()
            .unwrap_or_else(|| paths::basename(&path).to_owned());
        let mut issued = Issued::new(
            Claims::Attachment {
                attachment_id: attachment_id.clone(),
                download,
                file_name: file_name.clone(),
                mime_type: served,
                mcp_app,
                mcp_app_document_id: mcp_app_document_id.clone().filter(|_| mcp_app),
                expires_at,
            },
            name,
        );
        if generic.is_none() {
            issued.dimensions = File::open(&path)
                .ok()
                .and_then(|mut file| dimensions_of(&mut file, &path));
        }
        Ok(issued)
    }

    /// Makes a URL for a resource.
    pub fn issue(
        &self,
        resource: &Resource,
        context: &IssueContext,
        now_ms: u64,
    ) -> Result<IssuedUrl, AssetError> {
        let named = match resource {
            Resource::MediaFile { path, .. } => Some(path),
            Resource::DraftWorkspaceFile { cwd, .. } => Some(cwd),
            Resource::ProjectFavicon { cwd } => Some(cwd),
            Resource::WorkspaceFile { .. } => context.workspace_root.as_ref(),
            Resource::Attachment { .. } => None,
        };
        let disk = named
            .filter(|path| paths::is_absolute(path))
            .or(context.workspace_root.as_ref())
            .unwrap_or(&self.server.state_dir);
        let (this, resource, context) = (self.clone(), resource.clone(), context.clone());
        blocking::run(disk, move || this.issue_now(&resource, &context, now_ms))
            .unwrap_or(Err(AssetError::Inspection))
    }

    fn issue_now(
        &self,
        resource: &Resource,
        context: &IssueContext,
        now_ms: u64,
    ) -> Result<IssuedUrl, AssetError> {
        let expires_at = now_ms + TOKEN_TTL_MS;
        let home = &self.server.home;
        let normalized = |root: &str| {
            normalize_root(root, home, false).map_err(|_| AssetError::RootNormalization)
        };
        let host_path = |path: &str| {
            if path.starts_with("~/") || path.starts_with("~\\") {
                paths::expand_home(path, home)
            } else {
                paths::expand_home(&paths::to_host_path(path), home)
            }
        };
        let workspace_root = context.workspace_root.as_deref();
        let issued = match resource {
            Resource::MediaFile { path, download } => {
                let mut requested = host_path(path);
                if !paths::is_absolute(&requested) {
                    let root = normalized(workspace_root.ok_or(AssetError::ContextNotFound)?)?;
                    requested = paths::resolve(&root, &requested);
                }
                self.media_claims(
                    &requested,
                    None,
                    workspace_root,
                    *download,
                    false,
                    expires_at,
                )?
            }
            Resource::WorkspaceFile { path } => {
                let root = normalized(workspace_root.ok_or(AssetError::ContextNotFound)?)?;
                self.workspace_claims(&root, path, None, expires_at)?
            }
            Resource::DraftWorkspaceFile {
                cwd,
                path,
                download,
            } => {
                let draft_root = workspace_root.unwrap_or(cwd);
                let requested = host_path(path);
                if paths::is_absolute(&requested) {
                    self.media_claims(
                        &requested,
                        None,
                        Some(draft_root),
                        *download,
                        false,
                        expires_at,
                    )?
                } else {
                    let root = normalized(draft_root)?;
                    self.workspace_claims(&root, path, Some(*download), expires_at)?
                }
            }
            Resource::Attachment { .. } => self.attachment_claims(resource, now_ms)?,
            Resource::ProjectFavicon { cwd } => self.favicon_claims(cwd, context, now_ms)?,
        };
        let token = self
            .signer
            .token(&issued.claims)
            .ok_or(AssetError::Signing)?;
        let proof = match &issued.claims {
            Claims::Attachment {
                mcp_app_document_id: Some(_),
                ..
            } => self.document_proof(&token),
            _ => None,
        };
        Ok(IssuedUrl {
            relative_url: format!(
                "{ROUTE_PREFIX}/{token}/{}",
                encode_component(&issued.file_name, URI_COMPONENT_KEEP)
            ),
            expires_at: issued.claims.expires_at(),
            source_path: issued.source_path,
            image_dimensions: issued.dimensions,
            file_revision: issued.revision,
            mcp_app_document_proof: proof,
        })
    }

    fn document_proof(&self, token: &str) -> Option<String> {
        let payload = token.split('.').next()?;
        let proof = self.signer.token(&format!("mcp-app-document:{payload}"))?;
        proof.split_once('.').map(|(_, tag)| tag.to_owned())
    }

    /// What a request for `{token}/{relative_path}` serves, checked against the disk as it
    /// is now. `None` is a 404.
    #[must_use]
    pub fn resolve(&self, token: &str, relative_path: &str, now_ms: u64) -> Option<ResolvedAsset> {
        let claims: Claims = self.signer.claims(token)?;
        if claims.expires_at() <= now_ms {
            return None;
        }
        let disk = match &claims {
            Claims::WorkspaceFile { workspace_root, .. }
            | Claims::WorkspaceFileExact { workspace_root, .. }
            | Claims::ProjectFavicon { workspace_root, .. } => workspace_root,
            Claims::MediaFileExact { file_path, .. }
            | Claims::ProjectFaviconExternal { file_path, .. } => file_path,
            Claims::Attachment { .. } => &self.server.state_dir,
        }
        .clone();
        let (this, token, relative) = (self.clone(), token.to_owned(), relative_path.to_owned());
        blocking::run(&disk, move || this.resolve_now(claims, &token, &relative))
            .inspect_err(|error| tracing::warn!(%error, "asset not served"))
            .ok()?
    }

    fn resolve_now(
        &self,
        claims: Claims,
        token: &str,
        relative_path: &str,
    ) -> Option<ResolvedAsset> {
        let plain = |path: String| ResolvedAsset {
            path,
            ..ResolvedAsset::default()
        };
        let icon = |path: String| is_project_icon_path(&path).then(|| plain(path));
        match claims {
            Claims::Attachment {
                attachment_id,
                download,
                file_name,
                mime_type,
                mcp_app,
                mcp_app_document_id,
                ..
            } => {
                let path = self.attachments.find(&attachment_id)?;
                if !fs::metadata(&path).ok()?.is_file() {
                    return None;
                }
                Some(ResolvedAsset {
                    path,
                    download,
                    file_name,
                    mime_type,
                    render_intent: mcp_app.then_some(RenderIntent::McpApp),
                    mcp_app_document_proof: mcp_app_document_id
                        .and_then(|_| self.document_proof(token)),
                    file: None,
                })
            }
            Claims::ProjectFavicon {
                workspace_root,
                relative_path,
                ..
            } => icon(self.workspace_file(&workspace_root, &relative_path?, None)?),
            Claims::ProjectFaviconExternal { file_path, .. } => self
                .canonical_file(&file_path)
                .filter(|real| *real == file_path)
                .and_then(icon),
            Claims::MediaFileExact {
                file_path,
                download,
                identity,
                ..
            } => {
                if decode_component(relative_path)? != paths::basename(&file_path)
                    || self.canonical_file(&file_path)? != file_path
                {
                    return None;
                }
                let mime_type = if download {
                    "application/octet-stream"
                } else {
                    preview_mime_type(&extension(&file_path))?
                };
                let media = open_media(&file_path).filter(|media| media.identity == identity)?;
                Some(ResolvedAsset {
                    download,
                    file_name: download.then(|| paths::basename(&file_path).to_owned()),
                    mime_type: Some(mime_type.to_owned()),
                    file: Some(media.file),
                    ..plain(file_path)
                })
            }
            Claims::WorkspaceFileExact {
                workspace_root,
                relative_path: claimed,
                ..
            } => {
                if decode_component(relative_path)? != Path::new(&claimed).file_name()?.to_str()? {
                    return None;
                }
                self.workspace_file(&workspace_root, &claimed, None)
                    .filter(|path| media::is_preview_entry_path(path))
                    .map(plain)
            }
            Claims::WorkspaceFile {
                workspace_root,
                base_relative_path,
                entry_file_name,
                ..
            } => {
                let requested = decode_component(relative_path)?;
                if !is_dependency_path(&requested) {
                    return None;
                }
                let joined = if base_relative_path == "." {
                    requested.clone()
                } else {
                    format!("{base_relative_path}/{requested}")
                };
                let entry = requested == entry_file_name;
                self.workspace_file(&workspace_root, &joined, Some((&base_relative_path, entry)))
                    .map(|path| ResolvedAsset {
                        render_intent: Some(RenderIntent::FilePreview),
                        ..plain(path)
                    })
            }
        }
    }
}
