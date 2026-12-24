//! What projects ask of the rest of the server.

use std::sync::Arc;

use serde_json::{Value, json};
use vanish_contracts::{ProjectId, RepositoryIdentity, ThreadId};
use vanish_core::model::BoxFuture;
use vanish_projects::{Host, ProjectSettings};
use vanish_settings::settings::Settings;
use vanish_setup::WorktreeSetups;
use vanish_workflows::tasks::ScheduledTasks;
use vanish_workspace::favicon::Favicons;
use vanish_workspace::identity::RepositoryIdentities;
use vanish_workspace::restore::Restorer;

use super::source::GitHost;
use crate::rpc::blocking;

pub(crate) struct ProjectsHost {
    pub(crate) identities: Arc<RepositoryIdentities>,
    pub(crate) favicons: Arc<Favicons>,
    pub(crate) restorer: Arc<Restorer>,
    pub(crate) setups: WorktreeSetups,
    pub(crate) scheduled: ScheduledTasks,
    pub(crate) source: Arc<GitHost>,
}

impl Host for ProjectsHost {
    fn enrich<'a>(
        &'a self,
        workspace_root: &'a str,
    ) -> BoxFuture<'a, (Option<RepositoryIdentity>, Option<String>)> {
        let (identities, favicons) = (Arc::clone(&self.identities), Arc::clone(&self.favicons));
        let root = workspace_root.to_owned();
        Box::pin(blocking(move || {
            // An unknown repository or icon is no reason to refuse a project.
            let identity = identities.resolve(&root, false).unwrap_or_else(|error| {
                tracing::debug!(%error, root, "the repository of a project is not known");
                None
            });
            let favicon = favicons.resolve(&root, None).unwrap_or_default();
            (identity, favicon)
        }))
    }

    fn forget(&self, workspace_roots: &[&str]) {
        for root in workspace_roots {
            self.favicons.invalidate(root);
            self.identities.invalidate(root);
        }
    }

    fn is_managed_worktree(&self, path: &str) -> bool {
        self.restorer.is_managed_worktree(path)
    }

    fn workspace_is_held(&self, thread: &ThreadId) -> bool {
        self.setups.workspace_is_held(thread)
    }

    fn move_thread_tasks<'a>(
        &'a self,
        threads: &'a [ThreadId],
        project: &'a ProjectId,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let moved = self.scheduled.move_thread_tasks(threads, project).await;
            moved.map_err(|error| error.to_string())
        })
    }

    fn cloned<'a>(&'a self, workspace_root: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(self.source.changed(workspace_root.as_ref()))
    }
}

pub(crate) struct Overrides(pub(crate) Arc<Settings>);

impl ProjectSettings for Overrides {
    fn overrides(&self, project: &ProjectId) -> Result<Option<Value>, String> {
        let settings = self.0.get().map_err(|error| error.to_string())?;
        settings
            .project_settings_overrides
            .get(project)
            .map(serde_json::to_value)
            .transpose()
            .map_err(|error| error.to_string())
    }

    fn change_overrides(
        &self,
        project: &ProjectId,
        change: Box<dyn FnOnce(Option<&Value>) -> Value + Send>,
    ) -> Result<(), String> {
        let changed = self.0.update_project_overrides(project.as_str(), change);
        changed.map(drop).map_err(|error| error.to_string())
    }

    fn remove_overrides(&self, project: &ProjectId) -> Result<(), String> {
        let patch = json!({ "projectSettingsOverrides": { project.as_str(): null } });
        let patch = serde_json::from_value(patch).map_err(|error| error.to_string())?;
        let changed = self.0.update(&patch);
        changed.map(drop).map_err(|error| error.to_string())
    }
}
