//! `request_secret`: a private card in the chat, whose answer the agent never sees.

use std::time::Duration;

use serde_json::{Value, json};
use vanish_contracts::{
    OrchestrationV2SecretRequestStatus as SecretStatus, OrchestratorMcpRequestSecretInput,
    OrchestratorMcpRequestSecretInputDelivery as Delivery, TurnItemId,
};
use vanish_core::threads::{SecretAnswer, SecretCard};

use crate::caller::{Call, command};
use crate::error::{Failure, ToolError, told};
use crate::host::{Saved, SecretError};
use crate::ids::{Keys, encoded, made};
use vanish_contracts::OrchestratorMcpFailureCode as Code;

const DEFAULT_WAIT: u64 = 10 * 60 * 1000;
const MAX_WAIT: u64 = 60 * 60 * 1000;

impl From<SecretError> for Failure {
    fn from(error: SecretError) -> Self {
        Self::new(Code::OrchestrationError, error.0)
    }
}

/// What the agent does next, when it got no secret.
fn note(status: &str) -> &'static str {
    match status {
        "declined" => {
            "The user declined. Don't ask for it in chat or another way; say what's blocked and go on without it."
        }
        "cancelled" => {
            "The card closed with the run. Ask again with a new clientRequestId only if the secret is still needed."
        }
        _ => {
            "No answer in time. Don't ask in chat; ask again with a new clientRequestId only if it is still needed."
        }
    }
}

impl Call<'_> {
    pub(super) async fn request_secret(
        &self,
        input: OrchestratorMcpRequestSecretInput,
    ) -> Result<Value, ToolError> {
        let parent = self.live_chat().await?;
        let refusal =
            "Asking for a secret requires an active run owned by this MCP provider session.";
        let owner = self.parent_run(&parent, refusal).await?;
        let by_reference = input.delivery == Some(Delivery::SecretRef);
        if input.fields.is_some() && (input.value.is_some() || by_reference) {
            return Err(Failure::invalid(
                "`fields` values are saved as files. Leave out `value` and `delivery: \"secretRef\"`.",
            )
            .into());
        }
        let keys = self.keys(input.client_request_id.as_deref());
        let host = &self.mcp.host;
        // A secret the user already pasted needs no card.
        if let Some(value) = &input.value {
            if by_reference {
                return Err(Failure::invalid(
                    "A pasted `value` is saved as a file. Leave out `delivery: \"secretRef\"`.",
                )
                .into());
            }
            let namespace = self.mcp.tokens.namespace(&self.caller.asker);
            let file = host
                .pasted_secret(self.thread_id()?, &namespace, &keys.key, value)
                .await
                .map_err(Failure::from)?;
            return Ok(json!({ "status": "saved", "file": file }));
        }
        let to_file = input.fields.is_some() || input.delivery == Some(Delivery::File);
        // One card per run and key: a repeated call finds the one it opened.
        let key = format!("{}:{}", owner.run.id, keys.key);
        let card = SecretCard {
            thread_id: parent.id.clone(),
            run_id: owner.run.id,
            node_id: owner.node,
            item_id: made(TurnItemId::new(format!(
                "turn-item:secret-request:{}:{}",
                encoded(parent.id.as_str()),
                encoded(&key),
            )))?,
        };
        let keys = self.keys(Some(&key));
        self.record_secret(&card, &keys, &input, to_file, SecretStatus::Pending)
            .await?;
        let timeout = Duration::from_millis(input.timeout_ms.unwrap_or(DEFAULT_WAIT).min(MAX_WAIT));
        let answer = tokio::select! {
            answer = self.mcp.threads.secret_answer(&card, timeout) => Some(answer),
            () = self.caller.cancel.cancelled() => None,
        };
        let status = match answer {
            Some(Ok(Some(SecretAnswer::Answered(status)))) => status,
            // Only this call can hand the agent the answer, so the card ends with it.
            unanswered => {
                let closed = self
                    .record_secret(&card, &keys, &input, to_file, SecretStatus::Cancelled)
                    .await;
                if let Err(error) = closed {
                    tracing::warn!(%error, "a card that asks for a secret stays open");
                }
                match unanswered {
                    None => return Err(Failure::unavailable().into()),
                    Some(Err(error)) => {
                        let error = format!("Unable to read the secret request: {error}");
                        return Err(Failure::new(Code::OrchestrationError, error).into());
                    }
                    Some(Ok(Some(_))) => SecretStatus::Cancelled,
                    // The user may have answered while the time ran out.
                    Some(Ok(None)) => match self.mcp.threads.secret_status(&card).await {
                        Ok(Some(status @ (SecretStatus::Saved | SecretStatus::Declined))) => status,
                        _ => {
                            return Ok(json!({ "status": "timed_out", "note": note("timed_out") }));
                        }
                    },
                }
            }
        };
        if status != SecretStatus::Saved {
            return Ok(json!({ "status": status, "note": note(status.as_str()) }));
        }
        if to_file {
            let saved = host
                .secret_to_file(&card.thread_id, &card.item_id)
                .await
                .map_err(Failure::from)?;
            return Ok(match saved {
                Saved::File(file) => json!({ "status": "saved", "file": file }),
                Saved::Files(files) => json!({ "status": "saved", "files": files }),
            });
        }
        match host.saved_secret(&card.thread_id, &card.item_id).await {
            Some(name) => Ok(json!({ "status": "saved", "secretRef": name })),
            None => Err(Failure::new(
                Code::OrchestrationError,
                "The user saved the secret, but it could not be read. Ask again with a new clientRequestId.",
            )
            .into()),
        }
    }

    async fn record_secret(
        &self,
        card: &SecretCard,
        keys: &Keys,
        input: &OrchestratorMcpRequestSecretInput,
        to_file: bool,
        status: SecretStatus,
    ) -> Result<(), Failure> {
        let mut body = json!({
            "type": "secret_request.record",
            "commandId": keys.command(&format!("secret-{status}"))?,
            "threadId": card.thread_id,
            "runId": card.run_id,
            "nodeId": card.node_id,
            "turnItemId": card.item_id,
            "label": input.label,
            "reason": input.reason,
            "secretStatus": status,
        });
        if let Some(url) = &input.url {
            body["url"] = json!(url);
        }
        if let Some(placeholder) = &input.placeholder {
            body["placeholder"] = json!(placeholder);
        }
        if to_file {
            body["delivery"] = json!("file");
        }
        if let Some(fields) = &input.fields {
            body["fields"] = json!(fields);
        }
        let recorded = self.mcp.threads.dispatch(command(body)?).await;
        recorded.map(|_| ()).map_err(|error| {
            Failure::new(
                Code::OrchestrationError,
                format!("Could not record the secret request: {}", told(&error)),
            )
        })
    }
}
