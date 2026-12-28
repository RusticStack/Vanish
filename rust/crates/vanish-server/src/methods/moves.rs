//! Moving a chat to another computer of the same person.

use std::sync::Arc;

use vanish_contracts::{
    Empty, OrchestrationV2ThreadHandoff, ThreadHandoffCancelInput, ThreadHandoffError,
    ThreadHandoffOptionsInput, ThreadHandoffOptionsOutput, ThreadHandoffScheduleInput,
    ThreadHandoffStartInput,
};

use crate::server::Server;

pub(super) async fn options(
    server: Arc<Server>,
    input: ThreadHandoffOptionsInput,
) -> Result<ThreadHandoffOptionsOutput, ThreadHandoffError> {
    server.peers.moves.options(&input.thread_id).await
}

pub(super) async fn start(
    server: Arc<Server>,
    input: ThreadHandoffStartInput,
) -> Result<OrchestrationV2ThreadHandoff, ThreadHandoffError> {
    server.peers.moves.start(input).await
}

pub(super) async fn schedule(
    server: Arc<Server>,
    input: ThreadHandoffScheduleInput,
) -> Result<OrchestrationV2ThreadHandoff, ThreadHandoffError> {
    server.peers.moves.schedule(input).await
}

pub(super) async fn cancel(
    server: Arc<Server>,
    input: ThreadHandoffCancelInput,
) -> Result<Empty, ThreadHandoffError> {
    server.peers.moves.cancel(input).await?;
    Ok(Empty::default())
}
