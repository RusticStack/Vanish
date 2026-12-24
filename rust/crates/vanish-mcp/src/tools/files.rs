//! Attachments: uploads of this chat, and a message that carries some (`toolkits/attachment`).

use serde::Deserialize;
use serde_json::{Map, Value, json};
use vanish_contracts::{
    AttachmentCreateUploadUrlInput, AttachmentDeleteInput, ChatAttachment, MessageId,
    OrchestrationV2Actor as Actor, OrchestrationV2CreationSource as Source, OrchestrationV2Run,
    OrchestratorMcpFailureCode as Code, ThreadId,
};
use vanish_core::model::Error;
use vanish_core::store::reads;
use vanish_core::threads::{Send, SendMode, ThreadError};
use vanish_workspace::attachments::id_thread_segment;

use super::Answer;
use super::threads::refused;
use crate::caller::Call;
use crate::error::Failure;
use crate::ids::{made, new_command, sha256};

#[derive(Deserialize)]
pub(super) struct PrepareInput {
    upload: AttachmentCreateUploadUrlInput,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SendInput {
    thread_id: Option<ThreadId>,
    client_request_id: Option<String>,
    message: Option<String>,
    attachments: Vec<ChatAttachment>,
}

pub(super) fn attachment_id(attachment: &ChatAttachment) -> &str {
    match attachment {
        ChatAttachment::Image(image) => &image.id,
        ChatAttachment::File(file) => &file.id,
        ChatAttachment::Unknown(other) => &other.id,
    }
}

/// An upload that no message has taken yet.
pub(super) fn is_pending(attachment: &ChatAttachment) -> bool {
    id_thread_segment(attachment_id(attachment)).as_deref() == Some("pending")
}

/// The command certainly had no effect, so its copied files belong to nothing.
pub(super) fn is_refused(error: &Error) -> bool {
    matches!(
        error,
        Error::CommandRejected { .. }
            | Error::ThreadAlreadyExists { .. }
            | Error::Projection { .. }
            | Error::ProviderAdapter { .. }
            | Error::CommandPreviouslyRejected { .. }
            | Error::CommandIdConflict { .. }
            | Error::CommandTypeConflict { .. }
            | Error::SubagentThreadReadOnly { .. }
            | Error::ThreadMoved { .. }
            | Error::ThreadAboveModeLimit { .. }
            | Error::ProviderSelectionBusy { .. }
            | Error::SteerBlockedByQuestion { .. }
    )
}

/// The same request gives the same text, whatever the order of its fields.
fn stable(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<(String, Value)> = fields
                .into_iter()
                .map(|(name, field)| (name, stable(field)))
                .collect();
            fields.sort_by(|(left, _), (right, _)| left.encode_utf16().cmp(right.encode_utf16()));
            Value::Object(fields.into_iter().collect::<Map<_, _>>())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(stable).collect()),
        value => value,
    }
}

impl Call<'_> {
    pub(super) async fn prepare_upload(&self, input: PrepareInput) -> Answer {
        self.acts().await?;
        let made = self.mcp.assets.create_upload_url(input.upload).await;
        let made = made.map_err(|error| Failure::internal(&format!("{error:?}")))?;
        self.mcp
            .uploads
            .add(made.attachment_id.clone(), self.owner());
        let url = self
            .mcp
            .host
            .origin()
            .map(|origin| format!("{origin}{}", made.relative_url));
        let mut shown = super::answer(made)?;
        if let Some(url) = url {
            shown["uploadUrl"] = json!(url);
        }
        Ok(shown)
    }

    fn owner(&self) -> String {
        self.mcp.tokens.namespace(&self.caller.asker)
    }

    pub(super) async fn discard_upload(&self, input: AttachmentDeleteInput) -> Answer {
        self.acts().await?;
        if !self.mcp.uploads.take(&input.attachment_id, &self.owner()) {
            return Err(Failure::invalid(
                "Only the caller that prepared a pending upload can discard it.",
            )
            .into());
        }
        self.mcp.assets.delete_attachment(input).await;
        Ok(json!({}))
    }

    /// The attachments as the target chat has them stored; an upload is taken as it was given.
    async fn owned(
        &self,
        thread: &ThreadId,
        attachments: Vec<ChatAttachment>,
    ) -> Result<Vec<ChatAttachment>, Failure> {
        let thread = thread.clone();
        let owned = self
            .read(move |conn| {
                let mut owned = Vec::with_capacity(attachments.len());
                for attachment in attachments {
                    if is_pending(&attachment) {
                        owned.push(attachment);
                        continue;
                    }
                    let mut stored = conn.prepare_cached(
                        "SELECT one.value FROM messages, json_each(messages.body, '$.attachments') AS one
                         WHERE messages.thread_id = ?1 AND json_extract(one.value, '$.id') = ?2
                         LIMIT 1",
                    )?;
                    let id = attachment_id(&attachment);
                    let mut rows = stored.query([thread.as_str(), id])?;
                    let Some(row) = rows.next()? else {
                        return Ok(None);
                    };
                    let body: String = row.get(0)?;
                    owned.push(serde_json::from_str(&body).unwrap_or(attachment));
                }
                Ok(Some(owned))
            })
            .await?;
        owned.ok_or_else(|| {
            Failure::invalid(
                "Attachments must be pending uploads or already belong to the target thread.",
            )
        })
    }

    pub(super) async fn send_attachments(&self, input: SendInput) -> Answer {
        let id = self.or_own(input.thread_id.as_ref())?.clone();
        let (_, threads) = self.acts_on(&[&id]).await?;
        let target = self.target(Some(&id)).await?;
        self.sendable(&target)?;
        if target.archived_at.is_some() {
            return Err(Failure::invalid(
                "Unarchive the target thread before sending attachments.",
            )
            .into());
        }
        let text = input.message.unwrap_or_default();
        let key = input.client_request_id.as_deref();
        let (command_id, message_id) = if key.is_some() {
            let command_id = self.keys(key).command("thread-send-attachments")?;
            // The files of the request, before they are taken over and get other ids.
            let request = stable(json!([command_id, id, text, input.attachments])).to_string();
            let message = format!("message:mcp:attachments:{}", sha256(&request));
            (command_id, made(MessageId::new(message))?)
        } else {
            let command_id = new_command()?;
            let message_id = made(MessageId::new(command_id.as_str()))?;
            (command_id, message_id)
        };
        let attachments = self.owned(&id, input.attachments).await?;
        // An upload is taken over only once, so a repeated call waits for the first.
        let _one = self.mcp.uploads.sending.lock().await;
        let shown = |run: &OrchestrationV2Run| {
            json!({
                "threadId": id,
                "messageId": message_id,
                "runId": run.id,
                "status": run.status,
            })
        };
        if key.is_some()
            && threads
                .has_accepted(&command_id)
                .await
                .map_err(Failure::from)?
        {
            let message = message_id.clone();
            let run = self
                .read(move |conn| {
                    let sent = reads::message(conn, &message)?;
                    match sent.and_then(|sent| sent.run_id) {
                        Some(run) => reads::run(conn, &run),
                        None => Ok(None),
                    }
                })
                .await?;
            return match run {
                Some(run) => Ok(shown(&run)),
                None => Err(Failure::invalid(
                    "This clientRequestId was already used for another send. Use a new key for a new message.",
                )
                .into()),
            };
        }
        let claimed = self.mcp.assets.claim(&id, attachments).await;
        let claimed =
            claimed.map_err(|error| Failure::new(Code::OrchestrationError, error.to_string()))?;
        let sent = threads
            .send(Send {
                thread_id: id.clone(),
                command_id,
                message_id: message_id.clone(),
                text,
                attachments: claimed.attachments,
                mode: SendMode::Auto,
                model_selection: None,
                fresh_context: false,
                output_schema: None,
                scheduled_task_id: None,
                sender_thread_id: self.own_id().cloned(),
                linked_sender: self.visitor_thread(),
                created_by: Actor::Agent,
                creation_source: Source::Mcp,
            })
            .await;
        match sent {
            Ok(sent) => Ok(shown(&sent.run)),
            Err(error) => {
                if !matches!(&error, ThreadError::Core(error) if !is_refused(error)) {
                    self.mcp.assets.release(claimed.paths).await;
                }
                Err(refused(error).into())
            }
        }
    }
}
