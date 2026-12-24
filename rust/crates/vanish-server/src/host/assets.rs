//! What files for clients need to know from storage.

use vanish_assets::{BoxFuture, Checkout, Host, HostError, ProjectIcon};
use vanish_contracts::{OrchestrationV2TurnItem, ThreadId, TurnItemId};
use vanish_core::store::reads;
use vanish_github::clone::{ClonePhase, CloneTracker};
use vanish_workspace::paths;

use super::records::Records;

pub(crate) struct AssetHost {
    pub(crate) records: Records,
    pub(crate) clones: CloneTracker,
}

fn failed(error: vanish_core::model::Error) -> HostError {
    HostError(error.to_string())
}

impl Host for AssetHost {
    fn workspace_root<'a>(
        &'a self,
        thread_id: &'a ThreadId,
    ) -> BoxFuture<'a, Result<Option<String>, HostError>> {
        Box::pin(async move {
            let Some(thread) = self.records.thread(thread_id).await.map_err(failed)? else {
                return Ok(None);
            };
            let project = self
                .records
                .project(&thread.project_id)
                .await
                .map_err(failed)?;
            Ok(project.map(|project| thread.worktree_path.unwrap_or(project.workspace_root)))
        })
    }

    fn project_icon<'a>(
        &'a self,
        cwd: &'a str,
    ) -> BoxFuture<'a, Result<Option<ProjectIcon>, HostError>> {
        Box::pin(async move {
            let projects = self.records.projects().await.map_err(failed)?;
            let project = projects
                .into_iter()
                .find(|project| paths::relative_within(&project.workspace_root, cwd).as_deref() == Some(""));
            Ok(project.map(|project| {
                let clone = self.clones.get(project.project_id.as_str());
                ProjectIcon {
                    path: project.favicon_path,
                    checkout: match clone.map(|clone| clone.phase) {
                        None => Checkout::Settled,
                        Some(ClonePhase::Done) => Checkout::Cloned,
                        Some(_) => Checkout::Cloning,
                    },
                }
            }))
        })
    }

    fn tool_output<'a>(
        &'a self,
        thread_id: &'a ThreadId,
        item_id: &'a TurnItemId,
    ) -> BoxFuture<'a, Result<Option<serde_json::Value>, HostError>> {
        let item_id = item_id.clone();
        Box::pin(async move {
            let item = self
                .records
                .store
                .read(move |conn| reads::turn_item(conn, &item_id))
                .await
                .map_err(failed)?;
            Ok(match item {
                Some(OrchestrationV2TurnItem::DynamicTool(item))
                    if item.thread_id == *thread_id =>
                {
                    item.output
                }
                _ => None,
            })
        })
    }
}
