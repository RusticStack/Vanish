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
        provider: None,
        cause: None,
    }))
}

pub(super) async fn store_pasted(
    server: Arc<Server>,
    input: SecretStorePastedInput,
) -> Result<SecretStorePastedResult, SecretRequestError> {
    let pasted = match input {
        SecretStorePastedInput::Value(pasted) => pasted,
        SecretStorePastedInput::Reference(named) => {
            return Err(SecretRequestError {
                tag: Default::default(),
                reason: SecretRequestFailureReason::ReferenceUnreadable,
                provider: Some(named.reference.provider.to_string()),
                cause: None,
            });
        }
    };
    let key = ids::uuid().map_err(|_| SecretRequestError {
        tag: Default::default(),
        reason: SecretRequestFailureReason::StoreFailed,
        provider: None,
        cause: None,
    })?;
    let file = server
        .secrets
        .save_pasted(&pasted.thread_id, "composer", &key, pasted.value)
        .await?;
    Ok(SecretStorePastedResult { file })
}
