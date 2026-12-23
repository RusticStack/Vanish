//! Projects on disk: listings, searches, files, Git and task folders, put together once.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::runtime::Handle;
use vanish_git::{DriverPaths, Git, GitDriver, GitOptions};
use vanish_workspace::entries::Workspaces;
use vanish_workspace::files::Files;
use vanish_workspace::lease::Leases;
use vanish_workspace::paths::{self, ServerPaths};
use vanish_workspace::taskfolders::TaskFolders;

use crate::host::git::{Checkouts, Runner};
use crate::host::records::Records;
use crate::host::task_folders::TaskRecords;

pub(crate) struct Disk {
    pub(crate) git: Git,
    pub(crate) driver: GitDriver,
    pub(crate) runner: Arc<dyn vanish_workspace::git::Git>,
    pub(crate) workspaces: Workspaces,
    pub(crate) files: Files,
    pub(crate) server_paths: ServerPaths,
    pub(crate) leases: Leases,
    pub(crate) task_folders: TaskFolders,
}

pub(crate) struct Folders {
    pub(crate) state_dir: PathBuf,
    pub(crate) secrets_dir: PathBuf,
    pub(crate) worktrees_dir: PathBuf,
}

impl Disk {
    pub(crate) fn new(folders: &Folders, records: &Records) -> Self {
        let runtime = Handle::current();
        let git = Git::new(GitOptions {
            ceiling_directory: Some(records.home.clone()),
            env: Vec::new(),
        });
        let driver = GitDriver::new(
            git.clone(),
            DriverPaths {
                worktrees_dir: folders.worktrees_dir.clone(),
                home_dir: records.home.clone(),
            },
        );
        let runner: Arc<dyn vanish_workspace::git::Git> = Arc::new(Runner {
            git: git.clone(),
            runtime: runtime.clone(),
        });
        let home = records.home_text();
        let server_paths = ServerPaths {
            home: home.clone(),
            state_dir: paths::text(&folders.state_dir),
            secrets_dir: paths::text(&folders.secrets_dir),
        };
        let leases = Leases::default();
        let task_folders = TaskFolders::new(
            Arc::new(Checkouts {
                driver: driver.clone(),
                records: records.clone(),
                runtime: runtime.clone(),
            }),
            Arc::new(TaskRecords {
                records: records.clone(),
                runtime,
            }),
            leases.clone(),
            home.clone(),
        );
        Self {
            workspaces: Workspaces::new(Arc::clone(&runner), home),
            files: Files::new(server_paths.clone()),
            git,
            driver,
            runner,
            server_paths,
            leases,
            task_folders,
        }
    }
}
