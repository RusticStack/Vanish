//! What a person does to chats.

use std::sync::Arc;

use vanish_contracts::{
    CommandId, OrchestrationV2Command, OrchestrationV2DispatchCommandError,
    OrchestrationV2DispatchCommandResult,
};
use vanish_core::model::Command;

use crate::errors::readable;
use crate::intake::IntakeError;
use crate::rpc::joined;
use crate::server::Server;

fn refused(
    command_id: CommandId,
    command_type: String,
    error: &IntakeError,
) -> OrchestrationV2DispatchCommandError {
    let detail = match error {
        IntakeError::Core(error) => readable(error),
        other => other.to_string(),
    };
    OrchestrationV2DispatchCommandError {
        tag: Default::default(),
        command_id,
        command_type,
        message: detail.clone(),
        detail: Some(detail),
        cause: Some(error.to_string().into()),
    }
}

pub(super) async fn dispatch(
    server: Arc<Server>,
    command: OrchestrationV2Command,
) -> Result<OrchestrationV2DispatchCommandResult, OrchestrationV2DispatchCommandError> {
    let command = Command::from(command);
    let (id, kind) = (command.command_id().clone(), command.type_name());
    // A command is not left half done when the window closes.
    let result = joined(tokio::spawn(async move {
        match command {
            Command::Client(command) => {
                if let OrchestrationV2Command::MessageDispatch(message) = &*command
                    && message.message_id.as_str().strip_suffix(":continue")
                        == Some(message.thread_id.as_str())
                {
                    server
                        .peers
                        .moves
                        .check_import(&message.thread_id)
                        .await
                        .map_err(IntakeError::Refused)?;
                }
                server.intake.dispatch(*command).await
            }
            Command::Server(_) => Err(IntakeError::Refused(
                "This command is not for clients.".to_owned(),
            )),
        }
    }))
    .await;
    result
        .map(|result| OrchestrationV2DispatchCommandResult {
            sequence: result.sequence,
        })
        .map_err(|error| {
            tracing::warn!(command = %id, kind, %error, "a command was refused");
            refused(id, kind, &error)
        })
}
