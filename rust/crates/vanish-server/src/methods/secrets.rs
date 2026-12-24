//! `secrets.*`: what a person answers an agent's request with, or pastes into the chat.

use std::sync::Arc;

use vanish_contracts::{
    SecretRequestAnswerInput, SecretRequestError, SecretRequestFailureReason,
    SecretStorePastedInput, SecretStorePastedResult,
};

use crate::ids;
use crate::server::Server;

pub(super) async fn answer(
    server: Arc<Server>,
    input: SecretRequestAnswerInput,
) -> Result<(), SecretRequestError> {
    // Not cut short when the window closes: a half stored answer would be cleared again.
    let answering = tokio::spawn(async move { server.secrets.answer(input).await });
    answering.await.unwrap_or(Err(SecretRequestError {
        tag: Default::default(),
        reason: SecretRequestFailureReason::StoreFailed,
        cause: None,
    }))
}

pub(super) async fn store_pasted(
    server: Arc<Server>,
    input: SecretStorePastedInput,
) -> Result<SecretStorePastedResult, SecretRequestError> {
    let key = ids::uuid().map_err(|_| SecretRequestError {
        tag: Default::default(),
        reason: SecretRequestFailureReason::StoreFailed,
        cause: None,
    })?;
    let file = server
        .secrets
        .save_pasted(&input.thread_id, "composer", &key, input.value)
        .await?;
    Ok(SecretStorePastedResult { file })
}
