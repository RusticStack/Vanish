//! The files clients show and send: signed addresses for them, the answers to those addresses,
//! uploads, and the stored files of messages.
//!
//! What may be read, and how it is served, is decided in `vanish-workspace` (`assets`, `serve`,
//! `attachments`, `favicon`). This crate joins it to the methods of the contracts, to HTTP and to
//! what only the running server knows ([`Host`]).

// The contract's error carries the resource that was asked for.
#![allow(clippy::result_large_err)]

mod body;
mod http;
mod images;
mod revisions;
mod scripts;
mod store;
mod token;

use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use vanish_contracts::{
    AssetAttachmentNotFoundError, AssetCreateUrlInput, AssetCreateUrlResult, AssetImageDimensions,
    AssetPreviewTypeValidationError, AssetProjectFaviconInspectionError,
    AssetProjectFaviconNotFoundError, AssetProjectFaviconResolutionError, AssetResource,
    AssetResourceAttachmentDisposition, AssetResourceToolOutputImage, AssetSigningKeyLoadError,
    AssetSourceControlMediaUrlValidationError, AssetWorkspaceAssetInspectionError,
    AssetWorkspaceAssetNotFoundError, AssetWorkspaceContextNotFoundError,
    AssetWorkspaceContextResolutionError, AssetWorkspacePathValidationError,
    AssetWorkspaceResolutionError, AssetWorkspaceRootNormalizationError, AssetsCreateUrlError,
    AttachmentCreateUploadUrlInput, AttachmentCreateUploadUrlResult, AttachmentDeleteInput,
    AttachmentUploadSigningKeyError, ChatAttachment, PersistChatAttachmentsError,
    PersistChatAttachmentsInput, PersistChatAttachmentsResult, ThreadId, TurnItemId,
};
use vanish_workspace::assets::{AssetError, IssueContext, IssuedUrl, ROUTE_PREFIX, Resource};
use vanish_workspace::attachments::{AttachmentType, Attachments};
use vanish_workspace::favicon::Favicons;
use vanish_workspace::paths::{self, ServerPaths};
use vanish_workspace::signer::Signer;

pub use body::FileBody;
pub use store::{ClaimError, Claimed, extracted_text_path};

use revisions::{Page, Revisions};
use token::{Claims, Tokens};

/// The name of the signing key in the server's secret store: 32 random bytes.
pub const SIGNING_KEY: &str = "asset-access-signing-key";
const TOKEN_TTL_MS: u64 = 60 * 60 * 1000;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Why the server's own records could not be read.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct HostError(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Checkout {
    /// Not cloned by this server, or long ago.
    #[default]
    Settled,
    Cloning,
    /// A clone into the project's folder has just ended.
    Cloned,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectIcon {
    /// The icon the project's settings name.
    pub path: Option<String>,
    pub checkout: Checkout,
}

/// What the running server knows and this crate does not.
pub trait Host: Send + Sync {
    /// The folder a thread works in: its worktree, or else its project's folder. `None` when its
    /// project is gone.
    fn workspace_root<'a>(
        &'a self,
        thread_id: &'a ThreadId,
    ) -> BoxFuture<'a, Result<Option<String>, HostError>>;

    /// The active project whose folder this is.
    fn project_icon<'a>(
        &'a self,
        cwd: &'a str,
    ) -> BoxFuture<'a, Result<Option<ProjectIcon>, HostError>>;

    /// The `output` of a `dynamic_tool` item with its image data. `None` for any other item.
    fn tool_output<'a>(
        &'a self,
        thread_id: &'a ThreadId,
        item_id: &'a TurnItemId,
    ) -> BoxFuture<'a, Result<Option<Value>, HostError>>;
}

/// Folders of the server. No address is given for its secrets and databases.
#[derive(Debug, Clone)]
pub struct Config {
    pub home: String,
    pub state_dir: String,
    pub secrets_dir: String,
    pub attachments_dir: String,
}

#[derive(Clone)]
pub struct Assets {
    files: vanish_workspace::assets::Assets,
    store: Arc<Attachments>,
    favicons: Arc<Favicons>,
    signer: Signer,
    tokens: Tokens,
    revisions: Arc<Revisions>,
    host: Arc<dyn Host>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

macro_rules! failure {
    ($name:ident { $($field:ident $(: $value:expr)?),* }) => {
        AssetsCreateUrlError::$name($name {
            tag: Default::default(),
            $($field $(: $value)?),*
        })
    };
}

fn create_url_error(error: &AssetError, resource: AssetResource) -> AssetsCreateUrlError {
    let cause = Value::from(error.to_string());
    match error {
        AssetError::ContextNotFound => failure!(AssetWorkspaceContextNotFoundError { resource }),
        AssetError::RootNormalization => {
            failure!(AssetWorkspaceRootNormalizationError { resource, cause })
        }
        AssetError::PathValidation => {
            failure!(AssetWorkspacePathValidationError { resource, cause })
        }
        AssetError::MediaPreviewType | AssetError::WorkspacePreviewType => {
            failure!(AssetPreviewTypeValidationError { resource })
        }
        AssetError::MediaInspection | AssetError::Inspection => {
            failure!(AssetWorkspaceAssetInspectionError { resource, cause })
        }
        AssetError::MediaNotFound { checked_path } => failure!(AssetWorkspaceAssetNotFoundError {
            resource,
            checked_path: Some(checked_path.clone())
        }),
        AssetError::NotFound { checked_path } => failure!(AssetWorkspaceAssetNotFoundError {
            resource,
            checked_path: checked_path.clone()
        }),
        AssetError::Resolution => failure!(AssetWorkspaceResolutionError { resource, cause }),
        AssetError::AttachmentNotFound => failure!(AssetAttachmentNotFoundError { resource }),
        AssetError::FaviconResolution => {
            failure!(AssetProjectFaviconResolutionError { resource, cause })
        }
        AssetError::FaviconInspection => {
            failure!(AssetProjectFaviconInspectionError { resource, cause })
        }
        AssetError::FaviconNotFound => failure!(AssetProjectFaviconNotFoundError { resource }),
        AssetError::Signing => failure!(AssetSigningKeyLoadError { resource, cause }),
    }
}

/// The server's own records could not be read.
fn context_error(error: &HostError, resource: &AssetResource) -> AssetsCreateUrlError {
    failure!(AssetWorkspaceContextResolutionError {
        resource: resource.clone(),
        cause: error.to_string().into()
    })
}

fn url_result(issued: IssuedUrl, revision: Option<String>) -> AssetCreateUrlResult {
    AssetCreateUrlResult {
        relative_url: issued.relative_url,
        expires_at: issued.expires_at as f64,
        source_path: issued.source_path,
        image_dimensions: issued.image_dimensions.and_then(|size| {
            Some(AssetImageDimensions {
                width: u64::try_from(size.width).ok().filter(|width| *width > 0)?,
                height: u64::try_from(size.height)
                    .ok()
                    .filter(|height| *height > 0)?,
            })
        }),
        file_revision: issued.file_revision.or(revision),
        mcp_app_document_proof: issued.mcp_app_document_proof,
    }
}

impl Assets {
    /// # Errors
    /// If the attachments folder cannot be named absolutely.
    pub fn new(config: Config, signing_key: &[u8], host: Arc<dyn Host>) -> io::Result<Self> {
        let store = Arc::new(Attachments::new(&config.attachments_dir)?);
        let favicons = Arc::new(Favicons::new(config.home.clone()));
        let signer = Signer::new(signing_key);
        let server = ServerPaths {
            home: config.home,
            state_dir: config.state_dir,
            secrets_dir: config.secrets_dir,
        };
        Ok(Self {
            files: vanish_workspace::assets::Assets::new(
                signer.clone(),
                server,
                Arc::clone(&store),
                Arc::clone(&favicons),
            ),
            store,
            favicons,
            signer,
            tokens: Tokens::new(signing_key),
            revisions: Arc::new(Revisions::new()),
            host,
        })
    }

    /// The icons of projects, for whoever lists projects: the cache is the one the addresses use.
    #[must_use]
    pub fn favicons(&self) -> &Arc<Favicons> {
        &self.favicons
    }

    async fn thread_root(
        &self,
        thread_id: &ThreadId,
        resource: &AssetResource,
    ) -> Result<String, AssetsCreateUrlError> {
        match self.host.workspace_root(thread_id).await {
            Ok(Some(root)) => Ok(root),
            Ok(None) => Err(create_url_error(
                &AssetError::ContextNotFound,
                resource.clone(),
            )),
            Err(error) => Err(context_error(&error, resource)),
        }
    }

    /// `assets.createUrl`.
    pub async fn create_url(
        &self,
        input: AssetCreateUrlInput,
    ) -> Result<AssetCreateUrlResult, AssetsCreateUrlError> {
        let resource = input.resource;
        let mut context = IssueContext::default();
        let named = match &resource {
            AssetResource::ToolOutputImage(image) => {
                return self.tool_image_url(image, &resource).await;
            }
            AssetResource::NativeAppIcon(_) | AssetResource::EnvironmentThemeBackground(_) => {
                let error = AssetError::NotFound { checked_path: None };
                return Err(create_url_error(&error, resource));
            }
            // The client then loads the address itself, as it would without this server.
            AssetResource::GithubMedia(_) => {
                return Err(AssetsCreateUrlError::AssetGitHubMediaUrlValidationError(
                    AssetSourceControlMediaUrlValidationError {
                        tag: Default::default(),
                    },
                ));
            }
            AssetResource::WorkspaceFile(file) => {
                context.workspace_root = Some(self.thread_root(&file.thread_id, &resource).await?);
                Resource::WorkspaceFile {
                    path: file.path.clone(),
                }
            }
            AssetResource::MediaFile(file) => {
                // A network path is served only from the thread's own folder: Windows signs in to
                // whatever server a path names.
                if !paths::is_absolute(&file.path) || paths::is_network_path(&file.path) {
                    context.workspace_root =
                        Some(self.thread_root(&file.thread_id, &resource).await?);
                }
                Resource::MediaFile {
                    path: file.path.clone(),
                    download: file.disposition.is_some(),
                }
            }
            AssetResource::DraftWorkspaceFile(file) => Resource::DraftWorkspaceFile {
                cwd: file.cwd.clone(),
                path: file.path.clone(),
                download: file.disposition.is_some(),
            },
            AssetResource::Attachment(file) => Resource::Attachment {
                attachment_id: file.attachment_id.clone(),
                inline: file.disposition == Some(AssetResourceAttachmentDisposition::Inline),
                file_name: file.file_name.clone(),
                mime_type: file.mime_type.clone(),
                mcp_app: file.render_intent.is_some(),
                mcp_app_document_id: file.mcp_app_document_id.clone(),
            },
            AssetResource::ProjectFavicon(project) => {
                let icon = self
                    .host
                    .project_icon(&project.cwd)
                    .await
                    .map_err(|error| context_error(&error, &resource))?
                    .ok_or_else(|| {
                        create_url_error(&AssetError::ContextNotFound, resource.clone())
                    })?;
                context.project_favicon_path = icon.path;
                context.checkout_pending = icon.checkout == Checkout::Cloning;
                context.checkout_cloned = icon.checkout == Checkout::Cloned;
                Resource::ProjectFavicon {
                    cwd: project.cwd.clone(),
                }
            }
        };
        let this = self.clone();
        let issued = tokio::task::spawn_blocking(move || {
            let now = now_ms();
            let issued = this.files.issue(&named, &context, now)?;
            let revision = this
                .page_of(&issued.relative_url, now)
                .and_then(|page| this.revisions.revision(&page));
            Ok(url_result(issued, revision))
        });
        issued
            .await
            .unwrap_or(Err(AssetError::Inspection))
            .map_err(|error| create_url_error(&error, resource))
    }

    /// The HTML page an address opens, if it is one of a workspace.
    fn page_of(&self, url: &str, now_ms: u64) -> Option<Page> {
        let token = url
            .strip_prefix(ROUTE_PREFIX)?
            .strip_prefix('/')?
            .split('/')
            .next()?;
        self.tokens
            .verify(token, now_ms)?
            .page()
            .map(|(page, _)| page)
    }

    async fn tool_image_url(
        &self,
        image: &AssetResourceToolOutputImage,
        resource: &AssetResource,
    ) -> Result<AssetCreateUrlResult, AssetsCreateUrlError> {
        let failed = |error: HostError| {
            failure!(AssetWorkspaceAssetInspectionError {
                resource: resource.clone(),
                cause: error.to_string().into()
            })
        };
        let missing = || {
            create_url_error(
                &AssetError::NotFound { checked_path: None },
                resource.clone(),
            )
        };
        let index = usize::try_from(image.index).map_err(|_| missing())?;
        let found = self
            .tool_image(&image.thread_id, &image.item_id, index)
            .await
            .map_err(failed)?
            .ok_or_else(missing)?;
        let expires_at = now_ms() + TOKEN_TTL_MS;
        let token = self
            .tokens
            .issue(&Claims::ToolOutputImage {
                thread_id: image.thread_id.clone(),
                item_id: image.item_id.clone(),
                index,
                expires_at,
            })
            .ok_or_else(|| create_url_error(&AssetError::Signing, resource.clone()))?;
        let subtype = found.mime_type.trim_start_matches("image/");
        Ok(AssetCreateUrlResult {
            relative_url: format!(
                "{ROUTE_PREFIX}/{token}/image-{}.{subtype}",
                index.saturating_add(1)
            ),
            expires_at: expires_at as f64,
            source_path: None,
            image_dimensions: images::dimensions(&found.bytes),
            file_revision: None,
            mcp_app_document_proof: None,
        })
    }

    async fn tool_image(
        &self,
        thread_id: &ThreadId,
        item_id: &TurnItemId,
        index: usize,
    ) -> Result<Option<images::Image>, HostError> {
        let Some(output) = self.host.tool_output(thread_id, item_id).await? else {
            return Ok(None);
        };
        tokio::task::spawn_blocking(move || images::tool_output_image(&output, index))
            .await
            .map_err(|error| HostError(error.to_string()))
    }

    /// `assets.persistChatAttachments`.
    pub async fn persist_chat_attachments(
        &self,
        input: PersistChatAttachmentsInput,
    ) -> Result<PersistChatAttachmentsResult, PersistChatAttachmentsError> {
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || store::persist(&store, &input))
            .await
            .unwrap_or_else(|error| {
                Err(PersistChatAttachmentsError {
                    tag: Default::default(),
                    message: "Could not persist the attachments.".to_owned(),
                    cause: Some(error.to_string().into()),
                })
            })
            .map(|attachments| PersistChatAttachmentsResult { attachments })
    }

    /// `attachments.createUploadUrl`. Also removes abandoned uploads, at most every 15 minutes.
    pub async fn create_upload_url(
        &self,
        input: AttachmentCreateUploadUrlInput,
    ) -> Result<AttachmentCreateUploadUrlResult, AttachmentUploadSigningKeyError> {
        let (kind, name, mime_type, size) = match input {
            AttachmentCreateUploadUrlInput::Image(image) => (
                AttachmentType::Image,
                image.name,
                image.mime_type.as_str().to_owned(),
                image.size_bytes,
            ),
            AttachmentCreateUploadUrlInput::File(file) => (
                AttachmentType::File,
                file.name,
                file.mime_type,
                file.size_bytes,
            ),
        };
        let (store, signer) = (Arc::clone(&self.store), self.signer.clone());
        tokio::task::spawn_blocking(move || {
            store.issue_upload_url(&signer, kind, &name, &mime_type, size, now_ms())
        })
        .await
        .ok()
        .flatten()
        .map(|url| AttachmentCreateUploadUrlResult {
            attachment_id: url.attachment_id,
            relative_url: url.relative_url,
            expires_at: url.expires_at as f64,
        })
        .ok_or_else(|| AttachmentUploadSigningKeyError {
            tag: Default::default(),
            cause: "The upload address could not be signed.".into(),
        })
    }

    /// `attachments.delete`. Removes an upload no message has taken; anything else is left alone.
    pub async fn delete_attachment(&self, input: AttachmentDeleteInput) {
        let store = Arc::clone(&self.store);
        let deleted =
            tokio::task::spawn_blocking(move || store.delete_pending(&input.attachment_id));
        if let Err(error) = deleted.await {
            tracing::error!(%error, "could not delete an attachment");
        }
    }

    /// The stored file of an attachment.
    #[must_use]
    pub fn attachment_path(&self, id: &str) -> Option<String> {
        self.store.find(id)
    }

    /// Stores files the server made for a thread, all or nothing, and returns their ids.
    ///
    /// # Errors
    /// When a file cannot be written.
    pub async fn store(
        &self,
        thread_id: &ThreadId,
        files: Vec<(&'static str, Vec<u8>)>,
    ) -> io::Result<Vec<String>> {
        let store = Arc::clone(&self.store);
        let thread_id = thread_id.clone();
        tokio::task::spawn_blocking(move || store::store(&store, thread_id.as_str(), &files))
            .await
            .map_err(io::Error::other)?
    }

    /// Takes a message's pending uploads into its thread, before the message is sent. The copies
    /// get new ids; the other attachments are returned as they are.
    pub async fn claim(
        &self,
        thread_id: &ThreadId,
        attachments: Vec<ChatAttachment>,
    ) -> Result<Claimed, ClaimError> {
        let (store, thread_id) = (Arc::clone(&self.store), thread_id.as_str().to_owned());
        tokio::task::spawn_blocking(move || store::claim(&store, &thread_id, &attachments))
            .await
            .unwrap_or_else(|error| Err(ClaimError::from(error)))
    }

    /// Stores a file that came along with a chat from another computer, and returns the attachment
    /// under its id here; `None` for a kind this server does not know. Safe to do again.
    ///
    /// # Errors
    /// If the file cannot be copied.
    pub async fn receive(
        &self,
        thread_id: &ThreadId,
        attachment: ChatAttachment,
        from: PathBuf,
    ) -> io::Result<Option<ChatAttachment>> {
        let (store, thread_id) = (Arc::clone(&self.store), thread_id.as_str().to_owned());
        tokio::task::spawn_blocking(move || store::receive(&store, &thread_id, &attachment, &from))
            .await
            .map_err(io::Error::other)?
    }

    /// Removes what [`Self::claim`] copied, for a message that was not taken.
    pub async fn release(&self, paths: Vec<String>) {
        if paths.is_empty() {
            return;
        }
        if let Err(error) = tokio::task::spawn_blocking(move || store::release(&paths)).await {
            tracing::error!(%error, "could not remove copied attachments");
        }
    }

    /// Removes attachments and the text extracted from them, for a deleted thread.
    ///
    /// # Errors
    /// If a file is there and cannot be removed.
    pub async fn remove_attachments(&self, ids: Vec<String>) -> io::Result<()> {
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || store::remove(&store, &ids))
            .await
            .map_err(io::Error::other)?
    }
}
