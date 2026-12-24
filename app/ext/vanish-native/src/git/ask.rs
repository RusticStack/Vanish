//! Requests to a server, or to the invented repositories while no client runs.

use serde::Serialize;
use serde::de::DeserializeOwned;
use vanish_client::ServerKey;
use vanish_client::contracts::{
    self, Rpc, VcsRefreshStatusInput, VcsRefreshStatusResponse, methods,
};
use vanish_client::git::progress::said;
use vanish_client::git::status::ChangedFile;
use vanish_client::git::wire;

use super::folders::{self, Folder};
use super::invented;
use crate::live;

/// One request and its answer, or the text that says why there is none.
pub async fn ask<M: Rpc + 'static>(server: &ServerKey, input: M::Input) -> Result<M::Output, String>
where
    M::Input: Serialize,
    M::Output: DeserializeOwned + Send + 'static,
{
    let answer = match live::client() {
        Some(client) => {
            let answer = client.call::<M>(server.clone(), &input).await;
            answer.map_err(|error| error.to_string())
        }
        None => {
            let input = serde_json::to_value(&input).map_err(|error| error.to_string())?;
            invented::readiness().await;
            let method = M::METHOD.name();
            let answer = invented::answer(method, &input)
                .unwrap_or_else(|| Err(format!("No invented answer to {method}.")))?;
            contracts::json::from_str(&answer.to_string()).map_err(|error| error.to_string())
        }
    };
    answer.map_err(|text| said(&text).to_owned())
}

/// Has the folder read again. Its subscriptions get the result, so none is waited for.
pub fn refresh(folder: &Folder) {
    let folder = folder.clone();
    drop(folders::to_the_end(async move {
        let input = VcsRefreshStatusInput {
            cwd: folder.path.clone(),
            local_only: None,
            omit_result: Some(true),
        };
        // The subscription says what is wrong with the folder.
        let _ = ask::<methods::VcsRefreshStatus>(&folder.server, input).await;
    }));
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
