//! The setup of a new worktree as it is shown while it runs.

use std::sync::Arc;

use vanish_contracts::{
    Never, WorktreeSetupCancelInput, WorktreeSetupCancelResult, WorktreeSetupSubscribeInput,
    methods as m,
};

use crate::rpc::{End, Out};
use crate::server::Server;

pub(super) async fn watch(
    server: Arc<Server>,
    input: WorktreeSetupSubscribeInput,
    mut out: Out<m::SubscribeWorktreeSetup>,
) -> Result<(), End<Never>> {
    let mut updates = server.setups.subscribe(&input);
    while let Some(setup) = updates.next().await {
        out.send(&setup).await?;
    }
    Ok(())
}

pub(super) async fn cancel(
    server: Arc<Server>,
    input: WorktreeSetupCancelInput,
) -> Result<WorktreeSetupCancelResult, Never> {
    let cancelled = server.setups.cancel(&input.thread_id).await;
    Ok(WorktreeSetupCancelResult { cancelled })
}
