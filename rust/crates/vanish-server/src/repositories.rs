//! Which repository each project belongs to. Git is asked in the background, so reading the project
//! list never waits for it: what is new is told to open shells afterwards.

use std::sync::Arc;

use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;
use vanish_contracts::{RepositoryIdentity, SourceControlProviderKind};
use vanish_core::store::reads;
use vanish_core::streams::CoreStreams;
use vanish_github::GiteaHosts;
use vanish_projects::Projects;
use vanish_workspace::identity::RepositoryIdentities;

use crate::host::records::Records;

pub(crate) struct Repositories {
    identities: Arc<RepositoryIdentities>,
    hosts: watch::Receiver<GiteaHosts>,
    wanted: Notify,
}

impl Repositories {
    pub(crate) fn new(
        identities: Arc<RepositoryIdentities>,
        hosts: watch::Receiver<GiteaHosts>,
    ) -> Self {
        Self {
            identities,
            hosts,
            wanted: Notify::new(),
        }
    }

    /// The repository of a folder as far as it is known. An old or missing answer is looked up.
    pub(crate) fn known(&self, folder: &str) -> Option<RepositoryIdentity> {
        if !self.identities.is_fresh(folder) {
            self.wanted.notify_one();
        }
        let mut identity = self.identities.known(folder).flatten()?;
        if let Some(page) = self.hosts.borrow().web_url(&identity.locator.remote_url) {
            identity.provider = SourceControlProviderKind::new("gitea").ok();
            identity.web_url = Some(page);
        }
        Some(identity)
    }

    /// Looks at the projects' folders again, for a client that opens the project list.
    pub(crate) fn look(&self) {
        self.wanted.notify_one();
    }

    pub(crate) fn remotes_changed(&self, cwd: &str, common: &std::path::Path) {
        self.identities.invalidate(cwd);
        // The panel may have been opened in a linked worktree.
        if common.ends_with(".git")
            && let Some(root) = common.parent().and_then(std::path::Path::to_str)
        {
            self.identities.invalidate(root);
        }
        self.look();
    }

    /// Runs until the server stops.
    pub(crate) async fn run(
        &self,
        records: Records,
        streams: Arc<CoreStreams>,
        projects: Projects,
    ) {
        let mut hosts = self.hosts.clone();
        loop {
            tokio::select! {
                () = self.wanted.notified() => {}
                Ok(()) = hosts.changed() => {
                    // CLI discovery only affects the display address, not the Git keys.
                    streams.identities_changed();
                    continue;
                }
            }
            let listed = match records.store.read(reads::projects).await {
                Ok(listed) => listed,
                Err(error) => {
                    tracing::warn!(%error, "could not look at the projects");
                    continue;
                }
            };
            let listed: Vec<_> = listed
                .into_iter()
                .filter(|project| project.deleted_at.is_none())
                .collect();
            let mut looks = JoinSet::new();
            for project in &listed {
                let folder = project.workspace_root.clone();
                if self.identities.is_fresh(&folder) {
                    continue;
                }
                let identities = Arc::clone(&self.identities);
                looks.spawn_blocking(move || {
                    let before = identities.known(&folder).flatten();
                    identities
                        .resolve(&folder, false)
                        .is_ok_and(|now| now != before)
                });
            }
            while let Some(changed) = looks.join_next().await {
                if changed.unwrap_or_default() {
                    streams.identities_changed();
                }
            }
            for project in listed {
                if let Err(error) = projects.sync_folders(&project.project_id).await {
                    tracing::debug!(%error, "the folders of a project are not known");
                }
            }
        }
    }
}
