//! A thread launch against a real repository: the worktree is made, named and recorded and the
//! run released; a run interrupted while the setup script runs takes everything back.

use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use vanish_contracts::{
    CommandId, ProjectId, ServerSettings, TaskFolder, ThreadId, WorktreeLayoutCommandKind,
};
use vanish_core::Env;
use vanish_core::dispatch::{CommandSink, Dispatcher};
use vanish_core::dispatch::launch::{
    BranchNameRequest, InitialMessage, LaunchHost, LaunchInput, Launched, Launches, SetupScript,
    SetupScriptRequest,
};
use vanish_core::ids::RandomIds;
use vanish_core::model::BoxFuture;
use vanish_core::sessions::Sessions;
use vanish_core::sessions::replay::{self, ReplayConfig};
use vanish_core::streams::Live;
use vanish_core::testing::{FixedClock, FixedSettings, empty_store};
use vanish_git::{DriverPaths, Git, GitDriver, GitOptions};
use vanish_setup::WorktreeSetups;
use vanish_workspace::lease::Leases;
use vanish_workspace::taskfolders::{
    Claimed, Failure, NewWorktree, Project, TaskFolders, TaskHost, Thread, Worktrees,
};
use vanish_workspace::types::Cancel;

type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The project has one repository, so no task folder is ever made.
struct NoFolders {
    root: String,
}

impl TaskHost for NoFolders {
    fn project(&self, id: &ProjectId) -> Result<Option<Project>, String> {
        Ok(Some(Project {
            id: id.clone(),
            title: "Demo".to_owned(),
            workspace_root: self.root.clone(),
            tracked_folders: Vec::new(),
        }))
    }
    fn projects(&self) -> Result<Vec<Project>, String> {
        Ok(Vec::new())
    }
    fn thread(&self, _: &ThreadId) -> Result<Option<Thread>, String> {
        Ok(None)
    }
    fn thread_worktrees(&self) -> Result<Vec<(ThreadId, String)>, String> {
        Ok(Vec::new())
    }
    fn find_task_folder(&self, _: &[String]) -> Result<Option<TaskFolder>, String> {
        Ok(None)
    }
    fn put_task_folder(&self, _: &TaskFolder, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn remove_task_folder(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn worktrees_directory(&self) -> Option<String> {
        None
    }
    fn managed_worktree_directories(&self) -> Vec<String> {
        Vec::new()
    }
    fn start_from_origin(&self, _: &ProjectId) -> Result<bool, String> {
        Ok(false)
    }
    fn approved_command_hash(
        &self,
        _: &ProjectId,
        _: WorktreeLayoutCommandKind,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn layout_commands_denied(&self) -> Option<String> {
        None
    }
    fn full_access_denied(&self) -> Option<String> {
        None
    }
    fn run_layout_command(
        &self,
        _: &str,
        _: &str,
        _: &[(&'static str, String)],
        _: &Cancel,
    ) -> Result<(), String> {
        Err("no layout command".to_owned())
    }
}

impl Worktrees for NoFolders {
    fn has_commit(&self, _: &str, _: &str) -> Result<bool, Failure> {
        unimplemented!()
    }
    fn remote_exists(&self, _: &str, _: &str) -> Result<bool, Failure> {
        unimplemented!()
    }
    fn remote_branch_exists(&self, _: &str, _: &str, _: &str) -> Result<bool, Failure> {
        unimplemented!()
    }
    fn fetch_base_commit(
        &self,
        _: &str,
        _: &str,
        _: Option<(&str, &str)>,
    ) -> Result<Option<(String, String)>, Failure> {
        unimplemented!()
    }
    fn default_branch(&self, _: &str, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn current_branch(&self, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn local_branches(&self, _: &str) -> Result<Vec<String>, Failure> {
        unimplemented!()
    }
    fn create_worktree(
        &self,
        _: &NewWorktree<'_>,
        _: &Cancel,
        _: &mut dyn FnMut(Claimed),
    ) -> Result<(), Failure> {
        unimplemented!()
    }
    fn remove_worktree(&self, _: &str, _: &str, _: bool, _: bool) -> Result<(), Failure> {
        unimplemented!()
    }
    fn delete_branch(&self, _: &str, _: &str) -> Result<(), Failure> {
        unimplemented!()
    }
    fn prune_worktrees(&self, _: &str) -> Result<(), Failure> {
        unimplemented!()
    }
    fn rename_branch(&self, _: &str, _: &str, _: &str) -> Result<(), Failure> {
        unimplemented!()
    }
    fn primary_remote(&self, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn published_branch_ref(&self, _: &str, _: &str) -> Result<Option<String>, Failure> {
        unimplemented!()
    }
    fn remote_tracking_commit(&self, _: &str, _: &str, _: &str) -> Result<String, Failure> {
        unimplemented!()
    }
    fn update_submodules(&self, _: &str, _: &str) -> Result<(), Failure> {
        unimplemented!()
    }
}

struct Host {
    git: GitDriver,
    folders: Arc<TaskFolders>,
    /// The setup script never ends.
    endless_script: bool,
    closed: Mutex<Vec<String>>,
}

impl LaunchHost for Host {
    fn git(&self) -> GitDriver {
        self.git.clone()
    }
    fn task_folders(&self) -> Arc<TaskFolders> {
        Arc::clone(&self.folders)
    }
    fn project_blocked(&self, _: &ProjectId) -> Option<String> {
        None
    }
    fn is_scratch_project<'a>(&'a self, _: &'a ProjectId) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }
    fn folder_for_thread<'a>(
        &'a self,
        _: &'a ProjectId,
        _: &'a ThreadId,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>> {
        Box::pin(async { Ok(None) })
    }
    fn generate_branch_name(&self, _: BranchNameRequest) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async { Ok("add-login".to_owned()) })
    }
    fn start_setup_script(
        &self,
        request: SetupScriptRequest,
    ) -> BoxFuture<'_, Result<Option<SetupScript>, String>> {
        let script = self.endless_script.then(|| SetupScript {
            name: "setup".to_owned(),
            command: "npm ci".to_owned(),
            terminal_id: "setup-terminal".to_owned(),
            cwd: request.worktree_path,
            runs_alongside_agent: false,
            completion: Some(Box::pin(std::future::pending())),
        });
        Box::pin(async { Ok(script) })
    }
    fn close_terminal<'a>(&'a self, _: &'a ThreadId, terminal_id: &'a str) -> BoxFuture<'a, ()> {
        self.closed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(terminal_id.to_owned());
        Box::pin(async {})
    }
    fn rescan_workspace<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

fn git(cwd: &Path, args: &[&str]) -> Outcome<String> {
    let output = Process::new("git").current_dir(cwd).args(args).output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

struct World {
    env: Env,
    dispatcher: Dispatcher,
    launches: Launches,
    host: Arc<Host>,
    setups: WorktreeSetups,
    repository: PathBuf,
    _folder: tempfile::TempDir,
}

async fn world(endless_script: bool) -> Outcome<World> {
    let folder = tempfile::tempdir()?;
    let repository = folder.path().join("repository");
    std::fs::create_dir(&repository)?;
    git(&repository, &["init", "-q", "-b", "main"])?;
    git(
        &repository,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "first",
        ],
    )?;
    let clock = Arc::new(FixedClock("2026-12-24T10:00:00.000Z".parse()?));
    let mut settings = ServerSettings::default();
    settings.provider_instances.insert(
        serde_json::from_value(json!("replay"))?,
        serde_json::from_value(json!({ "driver": "replay" }))?,
    );
    let env = Env {
        store: empty_store(folder.path(), "core").await?,
        ids: Arc::new(RandomIds::new(clock.clone())),
        clock,
        settings: Arc::new(FixedSettings(Arc::new(settings))),
    };
    // Only asked whether the instance exists: no worker starts a turn here.
    let agent = replay::adapter(
        env.clone(),
        ReplayConfig {
            instance_id: serde_json::from_value(json!("replay"))?,
            attachments_dir: folder.path().join("attachments"),
            longest_pause: Some(Duration::ZERO),
        },
    );
    let sessions = Sessions::new(env.clone(), Arc::new(Live::default()), vec![Arc::new(agent)]);
    let dispatcher = Dispatcher::new(env.clone(), sessions);
    let records = Arc::new(NoFolders {
        root: repository.to_string_lossy().into_owned(),
    });
    let driver = GitDriver::new(
        Git::new(GitOptions {
            ceiling_directory: Some(folder.path().to_path_buf()),
            env: Vec::new(),
        }),
        DriverPaths {
            worktrees_dir: folder.path().join("worktrees"),
            home_dir: folder.path().to_path_buf(),
        },
    );
    let host = Arc::new(Host {
        git: driver,
        folders: Arc::new(TaskFolders::new(
            records.clone(),
            records,
            Leases::default(),
            folder.path().to_string_lossy().into_owned(),
        )),
        endless_script,
        closed: Mutex::default(),
    });
    let setups = WorktreeSetups::default();
    let launches = Launches::new(dispatcher.clone(), host.clone(), setups.clone());
    dispatcher
        .dispatch_project(serde_json::from_value(json!({
            "type": "project.create",
            "commandId": "command:project",
            "projectId": "project-1",
            "title": "Demo",
            "workspaceRoot": repository.to_string_lossy(),
        }))?)
        .await?;
    Ok(World {
        env,
        dispatcher,
        launches,
        host,
        setups,
        repository,
        _folder: folder,
    })
}

impl World {
    async fn launch(&self) -> Outcome<Launched> {
        let input = LaunchInput {
            command_id: CommandId::new("command:launch")?,
            thread_id: None,
            reuse_existing_thread: false,
            project_check_started_at: None,
            project_id: ProjectId::new("project-1")?,
            title: "Add login".to_owned(),
            review_pull_request: None,
            generate_title: false,
            title_renamed: false,
            model_selection: serde_json::from_value(
                json!({ "instanceId": "replay", "model": "default" }),
            )?,
            runtime_mode: serde_json::from_value(json!("full-access"))?,
            interaction_mode: serde_json::from_value(json!("default"))?,
            tool_overrides: None,
            group: None,
            workspace_strategy: serde_json::from_value(
                json!({ "type": "worktree", "baseRef": "main" }),
            )?,
            initial_message: Some(InitialMessage {
                message_id: serde_json::from_value(json!("message-1"))?,
                scheduled_task_id: None,
                sender_thread_id: None,
                linked_sender: None,
                text: "Add a login page".to_owned(),
                attachments: Vec::new(),
                context: None,
                output_schema: None,
            }),
            imported_native_thread: None,
            created_by: serde_json::from_value(json!("user"))?,
            creation_source: serde_json::from_value(json!("web"))?,
            link_origin: None,
            delegated_from: None,
            launched_from: None,
            workflow_run: None,
        };
        Ok(self.launches.launch(input).await?)
    }

    /// The stored JSON of one row.
    async fn row(&self, table: &'static str, id: &str) -> Outcome<Value> {
        let id = id.to_owned();
        let body: String = self
            .env
            .store
            .read(move |conn| {
                Ok(conn.query_row(
                    &format!("SELECT body FROM {table} WHERE id = ?1"),
                    [id],
                    |row| row.get(0),
                )?)
            })
            .await?;
        Ok(serde_json::from_str(&body)?)
    }

    /// Git runs in the background task, so this waits on real time.
    async fn until(&self, mut done: impl AsyncFnMut() -> Outcome<bool>) -> Outcome {
        for _ in 0..3000 {
            if done().await? {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Err("the preparation did not get there".into())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_launch_makes_names_and_records_the_worktree_then_releases_the_run() -> Outcome {
    let world = world(false).await?;
    let launched = world.launch().await?;
    let thread_id = launched.thread_id.to_string();
    let run_id = launched.run_id.ok_or("a run")?.to_string();
    world
        .until(async || {
            Ok(world.row("runs", &run_id).await?["status"] != "preparing"
                && !world.setups.workspace_is_held(&launched.thread_id))
        })
        .await?;
    let run = world.row("runs", &run_id).await?;
    let thread = world.row("threads", &thread_id).await?;
    let worktree = thread["worktreePath"].as_str().ok_or("a worktree")?;
    assert_eq!(thread["branch"], "add-login", "{run}");
    assert_eq!(
        git(Path::new(worktree), &["branch", "--show-current"])?,
        "add-login"
    );
    assert_ne!(run["status"], "failed", "{run}");
    assert_ne!(run["status"], "interrupted", "{run}");

    // The same command again answers from the receipt and prepares nothing twice.
    let again = world.launch().await?;
    assert_eq!(again.thread_id, launched.thread_id);
    assert!(again.resumed);
    assert_eq!(
        git(&world.repository, &["worktree", "list"])?.lines().count(),
        2
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_setup_takes_the_worktree_and_branch_back() -> Outcome {
    let world = world(true).await?;
    let launched = world.launch().await?;
    let thread_id = launched.thread_id.to_string();
    let run_id = launched.run_id.ok_or("a run")?.to_string();
    world
        .until(async || {
            Ok(world
                .setups
                .get(&launched.thread_id)
                .is_some_and(|snapshot| snapshot.setup_script.is_some()))
        })
        .await?;
    let thread = world.row("threads", &thread_id).await?;
    let worktree = PathBuf::from(thread["worktreePath"].as_str().ok_or("a worktree")?);
    world
        .dispatcher
        .dispatch(serde_json::from_value(json!({
            "type": "run.interrupt",
            "commandId": "command:interrupt",
            "threadId": thread_id,
            "runId": run_id,
        }))?)
        .await?;
    world
        .until(async || Ok(!world.setups.workspace_is_held(&launched.thread_id)))
        .await?;
    let thread = world.row("threads", &thread_id).await?;
    assert_eq!(thread["worktreePath"], Value::Null);
    assert_eq!(thread["branch"], Value::Null);
    assert!(!worktree.exists());
    assert_eq!(git(&world.repository, &["branch", "--format=%(refname:short)"])?, "main");
    let closed = world
        .host
        .closed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(closed, ["setup-terminal"]);
    assert_eq!(world.row("runs", &run_id).await?["status"], "interrupted");
    Ok(())
}
