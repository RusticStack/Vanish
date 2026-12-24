//! Files for clients: signed addresses, and the files of messages.

use std::sync::Arc;

use vanish_contracts::{
    AssetCreateUrlInput, AssetCreateUrlResult, AssetsCreateUrlError,
    AttachmentCreateUploadUrlInput, AttachmentCreateUploadUrlResult, AttachmentDeleteInput,
    AttachmentUploadSigningKeyError, Never, PersistChatAttachmentsError,
    PersistChatAttachmentsInput, PersistChatAttachmentsResult,
};

use crate::server::Server;

pub(super) async fn create_url(
    server: Arc<Server>,
    input: AssetCreateUrlInput,
) -> Result<AssetCreateUrlResult, AssetsCreateUrlError> {
    server.assets.create_url(input).await
}

pub(super) async fn persist(
    server: Arc<Server>,
    input: PersistChatAttachmentsInput,
) -> Result<PersistChatAttachmentsResult, PersistChatAttachmentsError> {
    server.assets.persist_chat_attachments(input).await
}

pub(super) async fn create_upload_url(
    server: Arc<Server>,
    input: AttachmentCreateUploadUrlInput,
) -> Result<AttachmentCreateUploadUrlResult, AttachmentUploadSigningKeyError> {
    server.assets.create_upload_url(input).await
}

pub(super) async fn delete(server: Arc<Server>, input: AttachmentDeleteInput) -> Result<(), Never> {
    server.assets.delete_attachment(input).await;
    Ok(())
}
