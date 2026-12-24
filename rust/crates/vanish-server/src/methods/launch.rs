//! Starting a chat.

use std::sync::Arc;

use vanish_contracts::{
    OrchestrationV2Actor, OrchestrationV2CreationSource, OrchestrationV2ThreadLaunchError,
    OrchestrationV2ThreadLaunchInput, OrchestrationV2ThreadLaunchInputWorkspaceStrategy as Strategy,
    OrchestrationV2ThreadLaunchResult, lit,
};
use vanish_core::dispatch::launch::{InitialMessage, LaunchError, LaunchInput};
use vanish_core::model::Error;
use vanish_settings::ownership::iso_now;

use crate::intake::IntakeError;
use crate::rpc::joined;
use crate::server::Server;

/// The operations whose text is meant for the person; the others are only written down.
fn told(error: &LaunchError) -> String {
    let own = error.operation.ends_with("Error");
    if own {
        error.detail.clone()
    } else {
        "Failed to launch thread".to_owned()
    }
}

async fn start(
    server: &Server,
    input: OrchestrationV2ThreadLaunchInput,
) -> Result<OrchestrationV2ThreadLaunchResult, IntakeError> {
    let checks = matches!(&input.workspace_strategy, Strategy::Worktree(new) if new.base_ref.is_none());
    let project_check_started_at = checks.then(iso_now);
    let launches = &server.launches;
    let workspace_strategy = launches.resolve_client_workspace_strategy(&input).await?;
    launches
        .check_worktree_base(&input.project_id, &workspace_strategy, Some(&input.command_id))
        .await?;
    let launched = server
        .intake
        .launch(
            launches,
            LaunchInput {
                command_id: input.command_id,
                thread_id: input.thread_id,
                reuse_existing_thread: input.reuse_existing_thread == Some(true),
                project_check_started_at,
                project_id: input.project_id,
                title: input.title,
                review_pull_request: None,
                generate_title: input.generate_title == Some(true),
                title_renamed: false,
                model_selection: input.model_selection,
                runtime_mode: input.runtime_mode,
                interaction_mode: input.interaction_mode,
                tool_overrides: None,
                group: input.group,
                workspace_strategy,
                initial_message: input.initial_message.map(|message| InitialMessage {
                    message_id: message.message_id,
                    scheduled_task_id: None,
                    sender_thread_id: None,
                    linked_sender: None,
                    text: message.text,
                    attachments: message.attachments,
                    context: message.context,
                    output_schema: None,
                }),
                imported_native_thread: None,
                created_by: OrchestrationV2Actor::User,
                creation_source: input
                    .creation_source
                    .unwrap_or(OrchestrationV2CreationSource::Web),
                link_origin: None,
                delegated_from: None,
                launched_from: None,
                workflow_run: None,
            },
        )
        .await?;
    let id = launched.thread_id.clone();
    let projection = server
        .records
        .store
        .read(move |conn| {
            vanish_core::read::wire_thread_projection(conn, &id)?
                .ok_or(Error::ThreadNotFound { thread_id: id })
        })
        .await?;
    Ok(OrchestrationV2ThreadLaunchResult {
        thread_id: launched.thread_id,
        projection,
        resumed: launched.resumed,
        sequence: launched.sequence,
    })
}

pub(super) async fn launch(
    server: Arc<Server>,
    input: OrchestrationV2ThreadLaunchInput,
) -> Result<OrchestrationV2ThreadLaunchResult, OrchestrationV2ThreadLaunchError> {
    let (command_id, project_id) = (input.command_id.clone(), input.project_id.clone());
    // A chat is not left half made when the window closes.
    let started = joined(tokio::spawn(async move { start(&server, input).await })).await;
    started.map_err(|error| {
        tracing::warn!(command = %command_id, %error, "a chat was not started");
        let (message, taken) = match &error {
            IntakeError::Launch(error) => (told(error), error.thread_id_taken),
            IntakeError::Core(_) => ("Failed to launch thread".to_owned(), false),
            other => (other.to_string(), false),
        };
        OrchestrationV2ThreadLaunchError {
            tag: Default::default(),
            command_id,
            project_id,
            message,
            cause: Some(error.to_string().into()),
            thread_id_taken: taken.then_some(lit::True),
        }
    })
}
