//! Projects on disk: listings, searches, files, Git and task folders, put together once.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::runtime::Handle;
use vanish_core::model::SettingsSource as _;
use vanish_git::status::Status;
use vanish_git::{DriverPaths, Git, GitDriver, GitOptions};
use vanish_workspace::entries::Workspaces;
use vanish_workspace::files::Files;
use vanish_workspace::lease::Leases;
use vanish_workspace::managed::scratch_folder_root;
use vanish_workspace::paths::{self, ServerPaths};
use vanish_workspace::restore::Restorer;
use vanish_workspace::taskfolders::TaskFolders;

use crate::background::Activity;
use crate::host::git::{Checkouts, Runner};
use crate::host::records::Records;
use crate::host::task_folders::TaskRecords;

pub(crate) struct Disk {
    pub(crate) git: Git,
    pub(crate) driver: GitDriver,
    pub(crate) status: Status,
    pub(crate) runner: Arc<dyn vanish_workspace::git::Git>,
    pub(crate) workspaces: Workspaces,
    pub(crate) files: Files,
    pub(crate) server_paths: ServerPaths,
    pub(crate) leases: Leases,
    pub(crate) task_folders: Arc<TaskFolders>,
    /// Brings worktrees back that were removed to save space.
    pub(crate) restorer: Arc<Restorer>,
}

pub(crate) struct Folders {
    pub(crate) base_dir: PathBuf,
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
        let settings = Arc::clone(&records.settings);
        let status = Status::new(
            git.clone(),
            Box::new(move || Activity::of(&settings.settings()).git_fetch_interval),
        );
        let driver = GitDriver::new(
            git.clone(),
            DriverPaths {
                worktrees_dir: folders.worktrees_dir.clone(),
                home_dir: records.home.clone(),
            },
        )
        .with_refs_generations(status.refs_generations().clone());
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
        let checkouts = Arc::new(Checkouts {
            driver: driver.clone(),
            records: records.clone(),
            runtime: runtime.clone(),
        });
        let task_records = Arc::new(TaskRecords {
            records: records.clone(),
            runtime,
        });
        let task_folders = Arc::new(TaskFolders::new(
            Arc::clone(&checkouts) as _,
            Arc::clone(&task_records) as _,
            leases.clone(),
            home.clone(),
        ));
        let restorer = Arc::new(Restorer::new(
            checkouts,
            task_records,
            Arc::clone(&task_folders),
            leases.clone(),
            scratch_folder_root(&paths::text(&folders.base_dir)),
            &server_paths.state_dir,
        ));
        Self {
            workspaces: Workspaces::new(Arc::clone(&runner), home),
            files: Files::with_leases(server_paths.clone(), leases.clone()),
            git,
            driver,
            status,
            runner,
            server_paths,
            leases,
            task_folders,
            restorer,
        }
    }
}
