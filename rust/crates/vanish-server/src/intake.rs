//! A person's command on its way to the dispatcher: uploads are taken into the chat first, and
//! taken back when the command is refused.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::Value;
use vanish_assets::{Assets, ClaimError, extracted_text_path};
use vanish_contracts::{
    ChatAttachment, CommandId, ComposerContextRecord, OrchestrationMessageContext,
    OrchestrationV2Actor, OrchestrationV2Command as Client, OrchestrationV2DomainEvent,
    OrchestrationV2RuntimeRequestResponseCapability as Capability, OrchestrationV2TurnItem,
    ProviderInstanceId, ThreadId,
    UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem as AnswerFile,
};
use vanish_core::dispatch::launch::{LaunchError, LaunchInput, Launched, Launches};
use vanish_core::dispatch::{CommandSink as _, Dispatcher};
use vanish_core::model::{DispatchResult, Error, SettingsSource as _};
use vanish_core::store::reads;
use vanish_core::threads::instance_enabled;
use vanish_workspace::attachments::id_thread_segment;

use crate::host::records::Records;
use crate::rpc::blocking;

#[derive(Debug, thiserror::Error)]
pub(crate) enum IntakeError {
    #[error(transparent)]
    Core(#[from] Error),
    #[error(transparent)]
    Files(#[from] ClaimError),
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error("{0}")]
    Refused(String),
}

#[derive(Clone)]
pub(crate) struct Intake {
    pub(crate) records: Records,
    pub(crate) dispatcher: Dispatcher,
    pub(crate) assets: Assets,
    pub(crate) launches: Launches,
}

/// Refused before anything was written, so the copies have no owner. Other failures can follow
/// the commit.
fn was_not_accepted(error: &IntakeError) -> bool {
    match error {
        IntakeError::Core(error) => matches!(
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
        ),
        IntakeError::Launch(error) => error.not_accepted,
        _ => true,
    }
}

fn id_of(attachment: &ChatAttachment) -> &str {
    match attachment {
        ChatAttachment::Image(image) => &image.id,
        ChatAttachment::File(file) => &file.id,
        ChatAttachment::Unknown(other) => &other.id,
    }
}

fn name_of(attachment: &ChatAttachment) -> &str {
    match attachment {
        ChatAttachment::Image(image) => &image.name,
        ChatAttachment::File(file) => &file.name,
        ChatAttachment::Unknown(other) => &other.name,
    }
}

fn from_answer(file: &AnswerFile) -> ChatAttachment {
    match file {
        AnswerFile::Image(image) => ChatAttachment::Image(image.clone()),
        AnswerFile::File(file) => ChatAttachment::File(file.clone().into()),
    }
}

fn to_answer(attachment: ChatAttachment) -> Option<AnswerFile> {
    match attachment {
        ChatAttachment::Image(image) => Some(AnswerFile::Image(image)),
        ChatAttachment::File(file) => Some(AnswerFile::File(file)),
        ChatAttachment::Unknown(_) => None,
    }
}

/// The notes of a message name its files by id, and claimed files have new ones.
fn follow(
    context: &mut OrchestrationMessageContext,
    before: &[ChatAttachment],
    after: &[ChatAttachment],
) {
    let ids: HashMap<&str, &str> = before
        .iter()
        .map(id_of)
        .zip(after.iter().map(id_of))
        .collect();
    for record in &mut context.records {
        let id = match record {
            ComposerContextRecord::Image(image) => &mut image.attachment_id,
            ComposerContextRecord::File(file) => &mut file.attachment_id,
            _ => continue,
        };
        if let Some(new) = ids.get(id.as_str()) {
            (*new).clone_into(id);
        }
    }
}

/// A quoted text as JSON writes it, for a name or path in an answer.
fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

/// What only the server says about a command never comes from a client.
fn from_a_person(command: &mut Client) {
    let person = OrchestrationV2Actor::User;
    match command {
        Client::ThreadCreate(create) => {
            create.created_by = person;
            create.link_origin = None;
            create.delegated_from = None;
            create.launched_from = None;
            create.initial_message = None;
            create.review_pull_request = None;
            create.workflow_run = None;
        }
        Client::MessageDispatch(message) => message.created_by = person,
        Client::RuntimeRequestRespond(answer) => answer.created_by = Some(person),
        Client::ThreadFork(fork) => fork.created_by = person,
        Client::ThreadMergeBack(merge) => merge.created_by = person,
        Client::DelegatedTaskRequest(task) => task.created_by = person,
        _ => {}
    }
}

impl Intake {
    pub(crate) async fn dispatch(
        &self,
        mut command: Client,
    ) -> Result<DispatchResult, IntakeError> {
        from_a_person(&mut command);
        self.ensure_instance_enabled(&command).await?;
        match command {
            Client::RuntimeRequestRespond(answer)
                if answer.attachments_by_question_id.is_some() =>
            {
                self.answer_with_files(answer).await
            }
            Client::MessageDispatch(message) => {
                self.with_files(Client::MessageDispatch(message)).await
            }
            Client::QueuedRunEdit(edit) if edit.attachments.is_some() => {
                // A retry of an accepted edit finds its receipt even after its files are gone.
                if !self.has_receipt(&edit.command_id).await? {
                    self.ensure_files_exist(edit.attachments.as_deref().unwrap_or_default())
                        .await?;
                }
                self.with_files(Client::QueuedRunEdit(edit)).await
            }
            Client::PreparedRunRetry(retry) => {
                let retried = self.launches.retry_preparation(
                    retry.command_id,
                    retry.thread_id,
                    retry.run_id,
                );
                Ok(retried.await?)
            }
            other => Ok(self.dispatcher.dispatch(other.into()).await?),
        }
    }

    async fn has_receipt(&self, command_id: &CommandId) -> Result<bool, Error> {
        let command_id = command_id.clone();
        self.records
            .store
            .read(move |conn| Ok(reads::receipt(conn, &command_id)?.is_some()))
            .await
    }

    /// The instance a command makes work must be one the project's settings allow.
    async fn ensure_instance_enabled(&self, command: &Client) -> Result<(), IntakeError> {
        type Asked = (
            ThreadId,
            Option<ProviderInstanceId>,
            Option<vanish_contracts::RunId>,
        );
        let (thread_id, instance, run_id): Asked = match command {
            Client::ThreadMetadataUpdate(update) if update.continuation.is_some() => {
                (update.thread_id.clone(), None, None)
            }
            Client::MessageDispatch(message) => {
                let model = message.model_selection.as_ref();
                let instance = model.map(|model| model.instance_id.clone());
                (message.thread_id.clone(), instance, None)
            }
            Client::DelegatedTaskRequest(task) => {
                let instance = task.model_selection.instance_id.clone();
                (task.parent_thread_id.clone(), Some(instance), None)
            }
            Client::PreparedRunRelease(run) => {
                (run.thread_id.clone(), None, Some(run.run_id.clone()))
            }
            Client::PreparedRunRetry(run) => {
                (run.thread_id.clone(), None, Some(run.run_id.clone()))
            }
            _ => return Ok(()),
        };
        let found = self
            .records
            .store
            .read(move |conn| {
                let Some(thread) = reads::thread(conn, &thread_id)? else {
                    return Err(Error::ThreadNotFound { thread_id });
                };
                let instance = match (run_id, instance) {
                    (Some(run_id), _) => {
                        let Some(run) = reads::run(conn, &run_id)? else {
                            return Ok(None);
                        };
                        run.provider_instance_id
                    }
                    (None, Some(instance)) => instance,
                    (None, None) => thread.model_selection.instance_id,
                };
                Ok(Some((thread.project_id, instance)))
            })
            .await?;
        if let Some((project_id, instance_id)) = found
            && !instance_enabled(
                &self.records.settings.settings(),
                Some(&project_id),
                &instance_id,
            )
        {
            return Err(IntakeError::Refused(format!(
                "Provider instance \"{instance_id}\" is disabled for project {project_id}."
            )));
        }
        Ok(())
    }

    /// A view that is behind can keep a file that another client's edit dropped and deleted.
    async fn ensure_files_exist(&self, attachments: &[ChatAttachment]) -> Result<(), IntakeError> {
        let assets = self.assets.clone();
        let attachments = attachments.to_vec();
        let gone = blocking(move || {
            attachments.into_iter().find(|attachment| {
                id_thread_segment(id_of(attachment)).as_deref() != Some("pending")
                    && assets.attachment_path(id_of(attachment)).is_none()
            })
        })
        .await;
        match gone {
            Some(gone) => Err(IntakeError::Refused(format!(
                "Attachment '{}' cannot be sent: attachment not found.",
                name_of(&gone)
            ))),
            None => Ok(()),
        }
    }

    /// Sends a message or an edit with its uploads taken into the thread.
    async fn with_files(&self, mut command: Client) -> Result<DispatchResult, IntakeError> {
        let (thread_id, command_id, attachments, context) = match &mut command {
            Client::MessageDispatch(message) => (
                &message.thread_id,
                &message.command_id,
                &mut message.attachments,
                &mut message.context,
            ),
            Client::QueuedRunEdit(edit) => (
                &edit.thread_id,
                &edit.command_id,
                edit.attachments.get_or_insert_default(),
                &mut edit.context,
            ),
            _ => return Ok(self.dispatcher.dispatch(command.into()).await?),
        };
        if attachments.is_empty() {
            return Ok(self.dispatcher.dispatch(command.into()).await?);
        }
        let claimed = match self.assets.claim(thread_id, attachments.clone()).await {
            Ok(claimed) => claimed,
            Err(error) => {
                // The upload may be gone when a sent message is sent again.
                if self.has_receipt(command_id).await? {
                    return Ok(self.dispatcher.dispatch(command.into()).await?);
                }
                return Err(error.into());
            }
        };
        if let Some(context) = context {
            follow(context, attachments, &claimed.attachments);
        }
        *attachments = claimed.attachments;
        let result = self
            .dispatcher
            .dispatch(command.into())
            .await
            .map_err(IntakeError::from);
        self.settle(claimed.paths, result, |events| {
            events
                .filter_map(|event| match event {
                    OrchestrationV2DomainEvent::MessageUpdated(message) => Some(
                        message
                            .payload
                            .attachments
                            .iter()
                            .map(id_of)
                            .map(str::to_owned),
                    ),
                    _ => None,
                })
                .flatten()
                .collect()
        })
        .await
    }

    async fn answer_with_files(
        &self,
        mut answer: Box<vanish_contracts::OrchestrationV2CommandRuntimeRequestRespond>,
    ) -> Result<DispatchResult, IntakeError> {
        let incoming = answer.attachments_by_question_id.take().unwrap_or_default();
        let files: Vec<ChatAttachment> = incoming.values().flatten().map(from_answer).collect();
        // All at once, so that the limit counts for the whole answer.
        let claimed = self.assets.claim(&answer.thread_id, files).await?;
        let mut left = claimed.attachments.into_iter();
        let by_question: IndexMap<String, Vec<ChatAttachment>> = incoming
            .into_iter()
            .map(|(question, files)| (question, left.by_ref().take(files.len()).collect()))
            .collect();
        match self.answers_with_paths(&answer, &by_question).await {
            Ok(answers) => answer.answers = Some(answers),
            Err(error) => {
                self.assets.release(claimed.paths).await;
                return Err(error);
            }
        }
        answer.attachments_by_question_id = Some(
            by_question
                .into_iter()
                .map(|(question, files)| {
                    (question, files.into_iter().filter_map(to_answer).collect())
                })
                .collect(),
        );
        let request_id = answer.request_id.clone();
        let result = self
            .dispatcher
            .dispatch(Client::RuntimeRequestRespond(answer).into())
            .await
            .map_err(IntakeError::from);
        // Without an answered question in the result, its delivery is still open.
        let answered = |event: &OrchestrationV2DomainEvent| match event {
            OrchestrationV2DomainEvent::TurnItemUpdated(item) => match &item.payload {
                OrchestrationV2TurnItem::UserInputRequest(item)
                    if item.request_id == request_id =>
                {
                    Some(item.question_answer.clone())
                }
                _ => None,
            },
            _ => None,
        };
        if let Ok(result) = &result
            && !result
                .stored_events
                .iter()
                .any(|stored| answered(&stored.event).is_some())
        {
            return Ok(result.clone());
        }
        self.settle(claimed.paths, result, |events| {
            events
                .filter_map(answered)
                .flatten()
                .flat_map(|answer| answer.attachments_by_question_id.into_values().flatten())
                .map(|file| id_of(&from_answer(&file)).to_owned())
                .collect()
        })
        .await
    }

    /// Providers read answers as text, so files are named by their path in it. An answer that
    /// goes as a message carries them as the message's own.
    async fn answers_with_paths(
        &self,
        answer: &vanish_contracts::OrchestrationV2CommandRuntimeRequestRespond,
        by_question: &IndexMap<String, Vec<ChatAttachment>>,
    ) -> Result<IndexMap<String, Value>, IntakeError> {
        let mut answers = answer.answers.clone().unwrap_or_default();
        let request_id = answer.request_id.clone();
        let request = self
            .records
            .store
            .read(move |conn| reads::runtime_request(conn, &request_id))
            .await?;
        if request
            .is_some_and(|request| matches!(request.response_capability, Capability::Message(_)))
        {
            return Ok(answers);
        }
        for (question, files) in by_question {
            let mut references = Vec::new();
            for file in files {
                let path = self.assets.attachment_path(id_of(file)).ok_or_else(|| {
                    IntakeError::Refused(format!(
                        "Attachment '{}' is no longer available. Attach it again.",
                        name_of(file)
                    ))
                })?;
                let kind = if matches!(file, ChatAttachment::Image(_)) {
                    "image"
                } else {
                    "file"
                };
                let text = extracted_text_path(&path)
                    .filter(|text| text.exists())
                    .map(|text| {
                        let text = quoted(&text.to_string_lossy());
                        format!(" (text extracted to: {text})")
                    });
                references.push(format!(
                    "Attached {kind} {}: {}{}",
                    quoted(name_of(file)),
                    quoted(&path),
                    text.unwrap_or_default()
                ));
            }
            if references.is_empty() {
                continue;
            }
            let text = references.join("\n");
            let whole = match answers.get(question) {
                Some(Value::Array(given)) => {
                    let mut given = given.clone();
                    given.push(text.into());
                    Value::Array(given)
                }
                Some(Value::String(given)) if !given.is_empty() => {
                    format!("{given}\n\n{text}").into()
                }
                _ => text.into(),
            };
            answers.insert(question.clone(), whole);
        }
        Ok(answers)
    }

    /// Starts a chat with the uploads of its first message taken into it.
    pub(crate) async fn launch(&self, mut input: LaunchInput) -> Result<Launched, IntakeError> {
        let launches = &self.launches;
        let Some(message) = &mut input.initial_message else {
            return Ok(launches.launch(input).await?);
        };
        let is_upload = |file| id_thread_segment(id_of(file)).as_deref() == Some("pending");
        if !message.attachments.iter().any(is_upload) {
            return Ok(launches.launch(input).await?);
        }
        let Some(thread_id) = &input.thread_id else {
            let why = "Uploaded attachments need a thread id at launch.";
            return Err(IntakeError::Refused(why.to_owned()));
        };
        let claimed = self
            .assets
            .claim(thread_id, message.attachments.clone())
            .await?;
        if let Some(context) = &mut message.context {
            follow(context, &message.attachments, &claimed.attachments);
        }
        message.attachments = claimed.attachments;
        let result = launches.launch(input).await.map_err(IntakeError::from);
        let unused = match &result {
            // Answered from its receipt: the chat has its own copies.
            Ok(launched) if launched.resumed => {
                let thread_id = launched.thread_id.clone();
                let messages = self
                    .records
                    .store
                    .read(move |conn| reads::messages(conn, &thread_id))
                    .await;
                let Ok(messages) = messages else {
                    return result;
                };
                let kept: HashSet<String> = messages
                    .iter()
                    .flat_map(|message| &message.attachments)
                    .filter_map(|file| self.assets.attachment_path(id_of(file)))
                    .collect();
                claimed
                    .paths
                    .into_iter()
                    .filter(|copy| !kept.contains(copy))
                    .collect()
            }
            Err(error) if was_not_accepted(error) => claimed.paths,
            _ => Vec::new(),
        };
        self.assets.release(unused).await;
        result
    }

    /// Removes the copies the stored events do not name: a repeated command was answered from
    /// its receipt and has its own.
    async fn settle(
        &self,
        copies: Vec<String>,
        result: Result<DispatchResult, IntakeError>,
        kept: impl FnOnce(&mut dyn Iterator<Item = &OrchestrationV2DomainEvent>) -> HashSet<String>,
    ) -> Result<DispatchResult, IntakeError> {
        let unused = match &result {
            Ok(result) => {
                let kept = kept(&mut result.stored_events.iter().map(|stored| &stored.event));
                let kept: HashSet<String> = kept
                    .iter()
                    .filter_map(|id| self.assets.attachment_path(id))
                    .collect();
                copies
                    .into_iter()
                    .filter(|copy| !kept.contains(copy))
                    .collect()
            }
            Err(error) if was_not_accepted(error) => copies,
            Err(_) => Vec::new(),
        };
        self.assets.release(unused).await;
        result
    }
}
