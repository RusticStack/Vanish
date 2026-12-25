//! Keeps the stored list of a project's folders in step with the disk. Clients read it off the
//! project; work on the server reads the disk itself.

use std::collections::HashMap;
use std::sync::PoisonError;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use vanish_contracts::ProjectId;
use vanish_workspace::folders;

use crate::error::ProjectError;
use crate::projects::{Projects, blocking, command_id, meta_update, project_change, to_the_end};
use crate::settings::Defaults;

const INTERVAL: Duration = Duration::from_secs(30);

/// When a project may be scanned again; `None` while it is being scanned.
pub(crate) type Synced = HashMap<ProjectId, Option<Instant>>;

impl Projects {
    /// Finds the repositories inside a project's folder and stores the list when it changed. For
    /// a client that opens the project list. Projects are scanned one after the other, and none
    /// again right after its last scan. `true` when it scanned.
    ///
    /// # Errors
    /// When the project cannot be read or stored.
    pub async fn sync_folders(&self, project_id: &ProjectId) -> Result<bool, ProjectError> {
        {
            let mut synced = self.0.synced.lock().unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            synced.retain(|_, due| due.is_none_or(|due| due > now));
            if synced.contains_key(project_id) {
                return Ok(false);
            }
            synced.insert(project_id.clone(), None);
        }
        let (this, id) = (self.clone(), project_id.clone());
        to_the_end(async move {
            let result = this.sync_now(&id).await;
            this.0
                .synced
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id, Some(Instant::now() + INTERVAL));
            result
        })
        .await
        .map(|()| true)
    }

    async fn sync_now(&self, id: &ProjectId) -> Result<(), ProjectError> {
        let _scan = self.0.scan.lock().await;
        let Some(project) = self.record(id).await? else {
            return Ok(());
        };
        let discovered = blocking({
            let (root, home) = (project.workspace_root.clone(), self.deps().home.clone());
            move || folders::discover(&root, &home)
        })
        .await?;
        if folders::merge(discovered.clone(), &project.tracked_folders) == project.tracked_folders {
            return Ok(());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let command_id = command_id(format!("project-folders:{id}:{now}"))?;
        let change = project_change(command_id.clone(), id.clone());
        self.commit(id, &command_id, Defaults::default(), move |current| {
            // An update during the scan may have moved the project or changed its folders.
            let Some(current) = current.project.filter(|current| {
                current.deleted_at.is_none() && current.workspace_root == project.workspace_root
            }) else {
                return Ok(None);
            };
            let tracked = folders::merge(discovered, &current.tracked_folders);
            Ok((tracked != current.tracked_folders)
                .then(|| meta_update(change, None, Some(tracked))))
        })
        .await
    }
}
