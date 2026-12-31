//! Which repository each project belongs to. Git is asked in the background, so reading the project
//! list never waits for it: what is new is told to open shells afterwards.

use std::sync::Arc;

use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;
use vanish_contracts::{RepositoryIdentity, SourceControlProviderKind};
use vanish_core::streams::CoreStreams;
use vanish_github::{Gitea, GiteaHosts};
use vanish_projects::Projects;
use vanish_workspace::identity::{GIT_PROCESSES, RepositoryIdentities, web_key};

use crate::host::records::Records;

pub(crate) struct Repositories {
    pub(crate) identities: Arc<RepositoryIdentities>,
    hosts: watch::Receiver<GiteaHosts>,
    gitea: Gitea,
    wanted: Notify,
}

impl Repositories {
    pub(crate) fn new(identities: Arc<RepositoryIdentities>, gitea: Gitea) -> Self {
        Self {
            identities,
            hosts: gitea.known_hosts(),
            gitea,
            wanted: Notify::new(),
        }
    }

    /// Only read published answers. A shell listing these must never start another scan.
    pub(crate) fn known(&self, folder: &str) -> Option<Option<RepositoryIdentity>> {
        let mut answer = self.identities.project(folder)?;
        if let Some(identity) = &mut answer
            && let Some(page) = self.hosts.borrow().web_url(&identity.locator.remote_url)
        {
            identity.canonical_key = web_key(&page);
            identity.provider = SourceControlProviderKind::new("gitea").ok();
            identity.web_url = Some(page);
        }
        Some(answer)
    }

    /// Resolve the selected remote on demand. A matching mirror never identifies
    /// the destination. Confirmation re-reads both Git and any Gitea SSH aliases.
    pub(crate) async fn move_key(&self, folder: String, confirm: bool) -> Option<String> {
        let identities = Arc::clone(&self.identities);
        let identity = crate::rpc::blocking(move || {
            if confirm {
                identities.resolve(&folder, true)
            } else {
                identities.for_picker(&folder)
            }
        })
        .await
        .ok()??;
        if let Some(page) = self
            .gitea
            .ssh_page(&identity.locator.remote_url, confirm)
            .await
        {
            return Some(web_key(&page));
        }
        Some(identity.canonical_key)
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

    async fn refresh<'a>(&self, roots: impl Iterator<Item = &'a str>) -> bool {
        let stale = self.identities.track_projects(roots);
        let mut looks = JoinSet::new();
        for folder in stale {
            if looks.len() >= GIT_PROCESSES {
                let _ = looks.join_next().await;
            }
            let identities = Arc::clone(&self.identities);
            looks.spawn_blocking(move || {
                let _ = identities.resolve(&folder, false);
            });
        }
        while looks.join_next().await.is_some() {}
        self.identities.publish_projects()
    }

    /// Runs until the server stops.
    pub(crate) async fn run(
        &self,
        records: Records,
        streams: Arc<CoreStreams>,
        projects: Projects,
    ) {
        let mut hosts = self.hosts.clone();
        let mut changes = records.store.project_root_changes();
        loop {
            let folders = tokio::select! {
                () = self.wanted.notified() => true,
                Ok(()) = changes.changed() => false,
                Ok(()) = hosts.changed() => {
                    // CLI discovery only affects the display address, not the Git keys.
                    streams.identities_changed();
                    continue;
                }
            };
            changes.borrow_and_update();
            let listed = match records.projects().await {
                Ok(listed) => listed,
                Err(error) => {
                    tracing::warn!(%error, "could not look at the projects");
                    continue;
                }
            };
            if self
                .refresh(listed.iter().map(|p| p.workspace_root.as_str()))
                .await
            {
                streams.identities_changed();
            }
            if !folders {
                continue;
            }
            for project in listed {
                if let Err(error) = projects.sync_folders(&project.project_id).await {
                    tracing::debug!(%error, "the folders of a project are not known");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use vanish_workspace::git::{Git, GitRequest};

    use super::*;

    struct Remotes {
        roots: AtomicUsize,
        listed: Mutex<Option<&'static str>>,
    }

    impl Git for Remotes {
        fn run(&self, request: &GitRequest<'_>, out: &mut dyn FnMut(&[u8])) -> io::Result<i32> {
            match request.args[0].as_str() {
                "rev-parse" => {
                    self.roots.fetch_add(1, Ordering::Relaxed);
                    out(format!("{}\n", request.cwd.display()).as_bytes());
                }
                "remote" => match *self.listed.lock().unwrap() {
                    Some(list) => out(list.as_bytes()),
                    None => return Ok(128),
                },
                "config" => return Ok(1),
                _ => panic!("unexpected command {:?}", request.args),
            }
            Ok(0)
        }
    }

    #[tokio::test]
    async fn project_discovery_settles_and_publishes_only_complete_changes() {
        let git = Arc::new(Remotes {
            roots: AtomicUsize::new(0),
            listed: Mutex::new(Some("origin\thttps://github.com/acme/demo.git (fetch)\n")),
        });
        let identities = Arc::new(RepositoryIdentities::with_ssh_config(
            git.clone(),
            Box::new(|_| None),
        ));
        let repositories = Repositories::new(identities, Gitea::default());
        let dir = tempfile::tempdir().unwrap();
        let roots: Vec<_> = (0..513)
            .map(|id| {
                let folder = dir.path().join(format!("project {id}"));
                std::fs::create_dir(&folder).unwrap();
                folder.to_str().unwrap().to_owned()
            })
            .collect();

        for count in [511, 512, 513] {
            let listed = || roots[..count].iter().map(String::as_str);
            assert!(repositories.refresh(listed()).await);
            for _ in 0..3 {
                assert!(listed().all(|root| repositories.known(root).flatten().is_some()));
            }
            assert!(!repositories.refresh(listed()).await);
            assert_eq!(git.roots.load(Ordering::Relaxed), count);
        }

        let root = roots[0].as_str();
        let shown = repositories.known(root);
        let listed = || [root, root].into_iter();
        *git.listed.lock().unwrap() = None;
        repositories.remotes_changed(root, dir.path());
        assert!(!repositories.refresh(listed()).await);
        assert_eq!(repositories.known(root), shown);
        assert_eq!(repositories.known(&roots[1]), None);
        assert_eq!(git.roots.load(Ordering::Relaxed), 514);

        *git.listed.lock().unwrap() = Some("origin\thttps://github.com/acme/next.git (fetch)\n");
        assert!(repositories.refresh(listed()).await);
        assert_eq!(
            repositories.known(root).flatten().unwrap().canonical_key,
            "github.com/acme/next"
        );
        *git.listed.lock().unwrap() = Some("");
        repositories.remotes_changed(root, dir.path());
        assert!(repositories.refresh(listed()).await);
        assert_eq!(repositories.known(root), Some(None));
    }
}
