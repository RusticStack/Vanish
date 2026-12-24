//! Requests to a server, or to the invented repositories while no client runs.

use serde::de::DeserializeOwned;
use vanish_client::ServerKey;
use vanish_client::contracts::{Rpc, VcsRefreshStatusInput, VcsRefreshStatusResponse, methods};
use vanish_client::git::progress::said;
use vanish_client::git::status::ChangedFile;
use vanish_client::git::wire;

use super::folders::{self, Folder};
use super::invented;
use crate::live;

/// One request and its answer, or the text that says why there is none.
pub async fn ask<M>(server: &ServerKey, input: M::Input) -> Result<M::Output, String>
where
    M: Rpc,
    M::Output: DeserializeOwned + Send + 'static,
{
    if live::client().is_none() {
        invented::readiness().await;
    }
    let answer = crate::ask::ask::<M>(server, &input).await;
    answer.map_err(|text| said(&text).to_owned())
}

/// Has the folder read again. Its subscriptions get the result, so none is waited for.
pub fn refresh(folder: &Folder) {
    let folder = folder.clone();
    drop(folders::to_the_end(async move {
        read_again(&folder, false).await;
    }));
}

/// The same, over once the server has read it. With `local_only` the remote is not asked.
pub async fn read_again(folder: &Folder, local_only: bool) {
    let input = VcsRefreshStatusInput {
        cwd: folder.path.clone(),
        local_only: local_only.then_some(true),
        omit_result: Some(true),
    };
    // The subscription says what is wrong with the folder.
    let _ = ask::<methods::VcsRefreshStatus>(&folder.server, input).await;
}

/// The files that differ from the last commit.
pub async fn changed_files(folder: &Folder) -> Result<Vec<ChangedFile>, String> {
    let input = VcsRefreshStatusInput {
        cwd: folder.path.clone(),
        local_only: Some(true),
        omit_result: None,
    };
    match ask::<methods::VcsRefreshStatus>(&folder.server, input).await? {
        VcsRefreshStatusResponse::VcsRefreshStatusResult(status) => Ok(wire::files(*status)),
        VcsRefreshStatusResponse::Omitted(_) => Ok(Vec::new()),
    }
}
