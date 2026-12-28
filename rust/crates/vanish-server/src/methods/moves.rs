//! Moving a chat to another computer of the same person.

use std::sync::Arc;

use vanish_contracts::{
    Empty, OrchestrationV2ThreadHandoff, ThreadHandoffCancelInput, ThreadHandoffError,
    ThreadHandoffOptionsInput, ThreadHandoffOptionsOutput, ThreadHandoffScheduleInput,
    ThreadHandoffStartInput, methods,
};

use crate::rpc::{End, Out};
use crate::server::Server;

pub(super) async fn options(
    server: Arc<Server>,
    input: ThreadHandoffOptionsInput,
) -> Result<ThreadHandoffOptionsOutput, ThreadHandoffError> {
    server.peers.moves.options(&input.thread_id).await
}

pub(super) async fn watch(
    server: Arc<Server>,
    input: ThreadHandoffOptionsInput,
    mut out: Out<methods::ThreadHandoffWatch>,
) -> Result<(), End<ThreadHandoffError>> {
    // One complete list replaces the previous one, even across a slow tunnel.
    let (progress, mut updates) = tokio::sync::watch::channel(None);
    let work = server
        .peers
        .moves
        .check_options(&input.thread_id, Some(&progress));
    tokio::pin!(work);
    loop {
        tokio::select! {
            biased;
            result = &mut work => {
                let last = result.map_err(End::Failed)?;
                out.send(&last).await?;
                return Ok(());
            }
            Ok(()) = updates.changed() => {
                let snapshot = updates.borrow_and_update().clone();
                if let Some(snapshot) = snapshot {
                    out.send(&snapshot).await?;
                }
            }
        }
    }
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
