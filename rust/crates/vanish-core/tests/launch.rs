//! Thread launches against real repositories: what they make, name and record, when the run is
//! released, and what a stopped, failed or repeated one leaves behind.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::oneshot;
use vanish_contracts::{
    CheckpointId, CheckpointScopeId, CommandId, OrchestrationV2CheckpointStatus, ProjectId,
    ProjectTrackedFolder, RunId, ServerSettings, TaskFolder, TaskFolderRepository, ThreadId,
    WorktreeLayoutCommandKind, WorktreeSetupPhase, WorktreeSetupSnapshot, WorktreeSetupStageId,
};
use vanish_core::Env;
use vanish_core::dispatch::launch::{
    BranchNameRequest, InitialMessage, LaunchHost, LaunchInput, Launched, Launches, SetupExit,
    SetupScript, SetupScriptRequest, WorkspaceStrategy,
};
use vanish_core::dispatch::{CommandSink, Dispatcher};
use vanish_core::ids::RandomIds;
use vanish_core::model::{BoxFuture, Command, EventExt as _, ProviderAdapter};
use vanish_core::sessions::Sessions;
use vanish_core::sessions::replay::{self, ReplayConfig};
use vanish_core::streams::Live;
use vanish_core::testing::{FixedClock, FixedSettings, Fixture, empty_store};
use vanish_git::{DriverPaths, Git, GitDriver, GitOptions};
use vanish_setup::WorktreeSetups;
use vanish_workspace::lease::Leases;
use vanish_workspace::taskfolders::{
    Claimed, Failure, NewWorktree, Project, TaskFolders, TaskHost, Thread, Worktrees,
};
use vanish_workspace::types::Cancel;

type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Two checkouts side by side when `library` is there, else a project with one repository, which
/// never gets a task folder.
struct Records {
    projects: Vec<Project>,
    worktrees: String,
    /// Each with its folder's real path.
    folders: Mutex<Vec<(TaskFolder, String)>>,
    /// The next worktree waits for this, and is refused on `false`.
    gate: Mutex<Option<mpsc::Receiver<bool>>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl TaskHost for Records {
    fn project(&self, id: &ProjectId) -> Result<Option<Project>, String> {
        Ok(self
            .projects
            .iter()
            .find(|project| project.id == *id)
            .cloned())
    }
    fn projects(&self) -> Result<Vec<Project>, String> {
        Ok(self.projects.clone())
    }
    fn thread(&self, _: &ThreadId) -> Result<Option<Thread>, String> {
        Ok(None)
    }
    fn thread_worktrees(&self) -> Result<Vec<(ThreadId, String)>, String> {
        Ok(Vec::new())
    }
    fn find_task_folder(&self, candidates: &[String]) -> Result<Option<TaskFolder>, String> {
        Ok(lock(&self.folders)
            .iter()
            .filter(|(folder, real)| candidates.contains(&folder.root) || candidates.contains(real))
            .max_by_key(|(folder, _)| folder.root.len())
            .map(|(folder, _)| folder.clone()))
    }
    fn put_task_folder(&self, folder: &TaskFolder, real_root: &str) -> Result<(), String> {
        let mut folders = lock(&self.folders);
        folders.retain(|(known, _)| known.root != folder.root);
        folders.push((folder.clone(), real_root.to_owned()));
        Ok(())
    }
    fn remove_task_folder(&self, root: &str) -> Result<(), String> {
        lock(&self.folders).retain(|(folder, _)| folder.root != root);
        Ok(())
    }
    fn worktrees_directory(&self) -> Option<String> {
        Some(self.worktrees.clone())
    }
    fn managed_worktree_directories(&self) -> Vec<String> {
        vec![self.worktrees.clone()]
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

fn run(cwd: &str, args: &[&str]) -> Result<String, Failure> {
    git(Path::new(cwd), args).map_err(|error| Failure::new(error.to_string()))
}

impl Worktrees for Records {
    fn has_commit(&self, cwd: &str, ref_name: &str) -> Result<bool, Failure> {
        let commit = format!("{ref_name}^{{commit}}");
        Ok(run(cwd, &["rev-parse", "--verify", "-q", &commit]).is_ok())
    }
    fn remote_exists(&self, _: &str, _: &str) -> Result<bool, Failure> {
        Ok(false)
    }
    fn remote_branch_exists(&self, _: &str, _: &str, _: &str) -> Result<bool, Failure> {
        Ok(false)
    }
    fn fetch_base_commit(
        &self,
        _: &str,
        _: &str,
        _: Option<(&str, &str)>,
    ) -> Result<Option<(String, String)>, Failure> {
        Ok(None)
    }
    fn default_branch(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn current_branch(&self, cwd: &str) -> Option<String> {
        run(cwd, &["symbolic-ref", "--short", "HEAD"]).ok()
    }
    fn local_branches(&self, cwd: &str) -> Result<Vec<String>, Failure> {
        let names = run(cwd, &["branch", "--format=%(refname:short)"])?;
        Ok(names.lines().map(str::to_owned).collect())
    }
    fn create_worktree(
        &self,
        request: &NewWorktree<'_>,
        _: &Cancel,
        progress: &mut dyn FnMut(Claimed),
    ) -> Result<(), Failure> {
        let gate = lock(&self.gate).take();
        if gate.is_some_and(|gate| gate.recv() != Ok(true)) {
            return Err(Failure::new("The disk is full."));
        }
        let mut args = vec!["worktree", "add"];
        if let Some(branch) = request.new_ref_name {
            args.extend(["-b", branch]);
        }
        args.extend([request.path, request.ref_name]);
        run(request.repository, &args)?;
        progress(Claimed::Worktree);
        Ok(())
    }
    fn remove_worktree(&self, cwd: &str, path: &str, _: bool, _: bool) -> Result<(), Failure> {
        run(cwd, &["worktree", "remove", "--force", path]).map(drop)
    }
    fn delete_branch(&self, cwd: &str, branch: &str) -> Result<(), Failure> {
        run(cwd, &["branch", "-D", branch]).map(drop)
    }
    fn prune_worktrees(&self, cwd: &str) -> Result<(), Failure> {
        run(cwd, &["worktree", "prune"]).map(drop)
    }
    fn rename_branch(&self, cwd: &str, old: &str, new: &str) -> Result<(), Failure> {
        run(cwd, &["branch", "-m", old, new]).map(drop)
    }
    fn primary_remote(&self, _: &str) -> Option<String> {
        None
    }
    fn published_branch_ref(&self, _: &str, _: &str) -> Result<Option<String>, Failure> {
        Ok(None)
    }
    fn remote_tracking_commit(&self, _: &str, _: &str, _: &str) -> Result<String, Failure> {
        Err(Failure::new("no remote"))
    }
    fn update_submodules(&self, _: &str, _: &str) -> Result<(), Failure> {
        Ok(())
    }
}

/// A setup script the test ends with an exit code.
struct Script {
    alongside: bool,
    exit: oneshot::Receiver<i32>,
}

struct Host {
    git: GitDriver,
    folders: Arc<TaskFolders>,
    /// The scripts of the next worktrees; without one the project has no setup script.
    scripts: Mutex<VecDeque<Script>>,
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
        let script = lock(&self.scripts).pop_front().map(|script| SetupScript {
            name: "setup".to_owned(),
            command: "npm ci".to_owned(),
            terminal_id: "setup-terminal".to_owned(),
            cwd: request.worktree_path,
            runs_alongside_agent: script.alongside,
            completion: Some(Box::pin(async move {
                let exit_code = script.exit.await.map_err(|error| error.to_string())?;
                Ok(SetupExit {
                    skipped: false,
                    exit_code: Some(exit_code),
                })
            })),
        });
        Box::pin(async { Ok(script) })
    }
    fn close_terminal<'a>(&'a self, _: &'a ThreadId, terminal_id: &'a str) -> BoxFuture<'a, ()> {
        lock(&self.closed).push(terminal_id.to_owned());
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

/// A repository with one commit on `main`.
fn repository(path: &Path) -> Outcome<String> {
    std::fs::create_dir(path)?;
    git(path, &["init", "-q", "-b", "main"])?;
    git(
        path,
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
    Ok(path.to_string_lossy().into_owned())
}

struct World {
    env: Env,
    dispatcher: Dispatcher,
    launches: Launches,
    host: Arc<Host>,
    records: Arc<Records>,
    setups: WorktreeSetups,
    folder: tempfile::TempDir,
}

/// The projects `project-1`, a repository with `library` tracked beside it if asked, and
/// `plain`, a folder without a repository.
async fn world(library: bool) -> Outcome<World> {
    let folder = tempfile::tempdir()?;
    let root = repository(&folder.path().join("repository"))?;
    let beside = repository(&folder.path().join("library"))?;
    let plain = folder.path().join("plain");
    std::fs::create_dir(&plain)?;
    let plain = plain.to_string_lossy().into_owned();
    let clock = Arc::new(FixedClock("2026-12-24T10:00:00.000Z".parse()?));
    let settings: ServerSettings = serde_json::from_value(json!({
        "providerInstances": { "replay": { "driver": "replay", "enabled": true } },
    }))?;
    let env = Env {
        store: empty_store(folder.path(), "core").await?,
        ids: Arc::new(RandomIds::new(clock.clone())),
        clock,
        settings: Arc::new(FixedSettings(Arc::new(settings))),
    };
    // Only asked whether the instances exist: no worker starts a turn here.
    let mut agents: Vec<Arc<dyn ProviderAdapter>> = Vec::new();
    for instance_id in ["replay", "codex"] {
        agents.push(Arc::new(replay::adapter(
            env.clone(),
            ReplayConfig {
                instance_id: serde_json::from_value(json!(instance_id))?,
                attachments_dir: folder.path().join("attachments"),
                longest_pause: Some(Duration::ZERO),
            },
        )));
    }
    let sessions = Sessions::new(env.clone(), Arc::new(Live::default()), agents);
    let dispatcher = Dispatcher::new(env.clone(), sessions);
    let tracked = library.then(|| ProjectTrackedFolder {
        path: beside,
        name: "library".to_owned(),
        discovered: None,
    });
    let records = Arc::new(Records {
        projects: vec![
            Project {
                id: ProjectId::new("project-1")?,
                title: "Demo".to_owned(),
                workspace_root: root,
                tracked_folders: tracked.into_iter().collect(),
            },
            Project {
                id: ProjectId::new("plain")?,
                title: "Notes".to_owned(),
                workspace_root: plain,
                tracked_folders: Vec::new(),
            },
        ],
        worktrees: folder.path().join("tasks").to_string_lossy().into_owned(),
        folders: Mutex::default(),
        gate: Mutex::default(),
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
            records.clone(),
            Leases::default(),
            folder.path().to_string_lossy().into_owned(),
        )),
        scripts: Mutex::default(),
        closed: Mutex::default(),
    });
    let setups = WorktreeSetups::default();
    let launches = Launches::new(dispatcher.clone(), host.clone(), setups.clone());
    for project in &records.projects {
        dispatcher
            .dispatch_project(serde_json::from_value(json!({
                "type": "project.create",
                "commandId": format!("command:{}", project.id),
                "projectId": project.id,
                "title": project.title,
                "workspaceRoot": project.workspace_root,
            }))?)
            .await?;
    }
    Ok(World {
        env,
        dispatcher,
        launches,
        host,
        records,
        setups,
        folder,
    })
}

impl World {
    fn repository(&self) -> PathBuf {
        self.folder.path().join("repository")
    }

    fn library(&self) -> PathBuf {
        self.folder.path().join("library")
    }

    /// The next worktree has a setup script; it runs until the test sends its exit code.
    fn script(&self, alongside: bool) -> oneshot::Sender<i32> {
        let (end, exit) = oneshot::channel();
        lock(&self.host.scripts).push_back(Script { alongside, exit });
        end
    }

    /// The next repository of a task folder is made, or refused, when the test says so.
    fn gate(&self) -> mpsc::Sender<bool> {
        let (open, gate) = mpsc::channel();
        *lock(&self.records.gate) = Some(gate);
        open
    }

    /// Launches into a new worktree of `main` with a first message.
    async fn launch(&self) -> Outcome<Launched> {
        let strategy = json!({ "type": "worktree", "baseRef": "main" });
        self.launch_as("launch", strategy, true).await
    }

    async fn launch_as(&self, name: &str, strategy: Value, message: bool) -> Outcome<Launched> {
        let input = LaunchInput {
            command_id: CommandId::new(format!("command:{name}"))?,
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
            workspace_strategy: serde_json::from_value(strategy)?,
            initial_message: message
                .then(|| {
                    Ok::<_, serde_json::Error>(InitialMessage {
                        message_id: serde_json::from_value(json!(format!("message:{name}")))?,
                        scheduled_task_id: None,
                        sender_thread_id: None,
                        linked_sender: None,
                        text: "Add a login page".to_owned(),
                        attachments: Vec::new(),
                        context: None,
                        output_schema: None,
                    })
                })
                .transpose()?,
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

    async fn thread(&self, thread_id: &ThreadId) -> Outcome<Value> {
        self.row("threads", thread_id.as_str()).await
    }

    async fn status(&self, run_id: &RunId) -> Outcome<Value> {
        Ok(self.row("runs", run_id.as_str()).await?["status"].clone())
    }

    /// The run left its preparation.
    async fn prepared(&self, launched: &Launched) -> Outcome {
        let run_id = launched.run_id.as_ref().ok_or("a run")?;
        self.until(async || {
            Ok(self.status(run_id).await? != "preparing"
                && !self.setups.workspace_is_held(&launched.thread_id))
        })
        .await
    }

    /// The setup script of the thread runs.
    async fn script_runs(&self, thread_id: &ThreadId) -> Outcome {
        self.until(async || {
            Ok(self
                .setups
                .get(thread_id)
                .is_some_and(|snapshot| snapshot.setup_script.is_some()))
        })
        .await
    }

    async fn interrupt(&self, launched: &Launched) -> Outcome {
        let run_id = launched.run_id.as_ref().ok_or("a run")?;
        self.dispatcher
            .dispatch(serde_json::from_value(json!({
                "type": "run.interrupt",
                "commandId": format!("command:interrupt:{run_id}"),
                "threadId": launched.thread_id,
                "runId": run_id,
            }))?)
            .await?;
        self.until(async || Ok(!self.setups.workspace_is_held(&launched.thread_id)))
            .await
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

fn branch_of(worktree: impl AsRef<Path>) -> Outcome<String> {
    git(worktree.as_ref(), &["branch", "--show-current"])
}

fn branches(repository: &Path) -> Outcome<Vec<String>> {
    let names = git(repository, &["branch", "--format=%(refname:short)"])?;
    Ok(names.lines().map(str::to_owned).collect())
}

fn worktree(thread: &Value) -> Outcome<PathBuf> {
    Ok(PathBuf::from(
        thread["worktreePath"].as_str().ok_or("a worktree")?,
    ))
}

fn stage(snapshot: &WorktreeSetupSnapshot, id: WorktreeSetupStageId) -> Outcome<Value> {
    let stage = snapshot.stages.iter().find(|stage| stage.id == id);
    Ok(serde_json::to_value(stage.ok_or("the stage")?)?)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_launch_makes_names_and_records_the_worktree_then_releases_the_run() -> Outcome {
    let world = world(false).await?;
    let launched = world.launch().await?;
    world.prepared(&launched).await?;
    let status = world
        .status(launched.run_id.as_ref().ok_or("a run")?)
        .await?;
    let thread = world.thread(&launched.thread_id).await?;
    assert_eq!(thread["branch"], "add-login");
    assert_eq!(branch_of(worktree(&thread)?)?, "add-login");
    assert_ne!(status, "failed");
    assert_ne!(status, "interrupted");

    // The same command again answers from the receipt and prepares nothing twice.
    let again = world.launch().await?;
    assert_eq!(again.thread_id, launched.thread_id);
    assert!(again.resumed);
    let worktrees = git(&world.repository(), &["worktree", "list"])?;
    assert_eq!(worktrees.lines().count(), 2);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_setup_takes_the_worktree_and_branch_back() -> Outcome {
    let world = world(false).await?;
    let _endless = world.script(false);
    let launched = world.launch().await?;
    world.script_runs(&launched.thread_id).await?;
    let made = worktree(&world.thread(&launched.thread_id).await?)?;
    world.interrupt(&launched).await?;
    let thread = world.thread(&launched.thread_id).await?;
    assert_eq!(thread["worktreePath"], Value::Null);
    assert_eq!(thread["branch"], Value::Null);
    assert!(!made.exists());
    assert_eq!(branches(&world.repository())?, ["main"]);
    assert_eq!(*lock(&world.host.closed), ["setup-terminal"]);
    let run_id = launched.run_id.ok_or("a run")?;
    assert_eq!(world.status(&run_id).await?, "interrupted");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn several_repositories_stand_side_by_side_and_go_together() -> Outcome {
    let world = world(true).await?;
    let launched = world.launch().await?;
    world.prepared(&launched).await?;
    let thread = world.thread(&launched.thread_id).await?;
    let first = lock(&world.records.folders)[0].0.clone();
    assert_eq!(thread["worktreePath"], first.project_path);
    assert_eq!(thread["branch"], "add-login");
    assert!(first.project_is_worktree);
    let library = &first.repositories[0].worktree_path;
    assert_eq!(branch_of(&first.project_path)?, "add-login");
    assert_eq!(branch_of(library)?, "add-login");

    // A second one is taken back whole when it is stopped, and only the second.
    let _endless = world.script(false);
    let strategy = json!({ "type": "worktree", "baseRef": "main" });
    let second = world.launch_as("second", strategy, true).await?;
    world.script_runs(&second.thread_id).await?;
    let made = worktree(&world.thread(&second.thread_id).await?)?;
    assert!(made.exists());
    world.interrupt(&second).await?;
    assert!(!made.exists());
    let thread = world.thread(&second.thread_id).await?;
    assert_eq!(thread["worktreePath"], Value::Null);
    assert_eq!(lock(&world.records.folders).len(), 1);
    for repository in [world.repository(), world.library()] {
        assert_eq!(branches(&repository)?, ["add-login", "main"]);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_that_share_a_worktree_get_its_new_name_and_keep_it() -> Outcome {
    let world = world(false).await?;
    let path = world.folder.path().join("shared");
    let shared = path.to_string_lossy().into_owned();
    let temporary = "vanish/0a1b2c3d";
    git(
        &world.repository(),
        &["worktree", "add", "-q", "-b", temporary, &shared, "main"],
    )?;
    let existing = |path: &str, branch: &str| json!({ "type": "existing_worktree", "worktreePath": path, "branch": branch });
    let quiet = world
        .launch_as("quiet", existing(&shared, temporary), false)
        .await?;
    assert_eq!(world.thread(&quiet.thread_id).await?["branch"], temporary);
    let named = world
        .launch_as("named", existing(&shared, temporary), true)
        .await?;
    world.prepared(&named).await?;
    assert_eq!(branch_of(&path)?, "add-login");
    for thread_id in [&named.thread_id, &quiet.thread_id] {
        assert_eq!(world.thread(thread_id).await?["branch"], "add-login");
    }

    // Stopping the launch that made a worktree leaves it to a thread that moved in meanwhile.
    let _endless = world.script(false);
    let maker = world.launch().await?;
    world.script_runs(&maker.thread_id).await?;
    let made = worktree(&world.thread(&maker.thread_id).await?)?;
    let branch = branch_of(&made)?;
    let guest = existing(&made.to_string_lossy(), &branch);
    let guest = world.launch_as("guest", guest, false).await?;
    world.interrupt(&maker).await?;
    assert!(made.exists());
    let guest = world.thread(&guest.thread_id).await?;
    assert_eq!(worktree(&guest)?, made);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_beside_the_agent_does_not_hold_the_run() -> Outcome {
    let world = world(false).await?;
    let script = world.script(true);
    let launched = world.launch().await?;
    world.prepared(&launched).await?;
    let snapshot = world.setups.get(&launched.thread_id).ok_or("a setup")?;
    let running = stage(&snapshot, WorktreeSetupStageId::SetupScript)?;
    assert_eq!(running["status"], "running");
    assert_eq!(snapshot.phase, WorktreeSetupPhase::Running);
    script.send(3).map_err(|_| "the script was not followed")?;
    world
        .until(async || {
            let snapshot = world.setups.get(&launched.thread_id);
            Ok(snapshot.is_some_and(|snapshot| snapshot.phase != WorktreeSetupPhase::Running))
        })
        .await?;
    let snapshot = world.setups.get(&launched.thread_id).ok_or("a setup")?;
    let ended = stage(&snapshot, WorktreeSetupStageId::SetupScript)?;
    assert_eq!(ended["status"], "failed");
    assert_eq!(ended["detail"], "exited with 3");
    // The agent already works, so its run and worktree stay.
    let run_id = launched.run_id.ok_or("a run")?;
    assert_ne!(world.status(&run_id).await?, "failed");
    assert!(worktree(&world.thread(&launched.thread_id).await?)?.exists());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_runs_in_the_worktree_the_failed_setup_left() -> Outcome {
    let world = world(false).await?;
    let script = world.script(false);
    let launched = world.launch().await?;
    script.send(1).map_err(|_| "the script was not followed")?;
    world.prepared(&launched).await?;
    let run_id = launched.run_id.clone().ok_or("a run")?;
    assert_eq!(world.status(&run_id).await?, "failed");
    let before = world.thread(&launched.thread_id).await?;
    let made = worktree(&before)?;
    std::fs::write(made.join("draft.txt"), "mine")?;

    let script = world.script(false);
    world
        .launches
        .retry_preparation(
            CommandId::new("command:retry")?,
            launched.thread_id.clone(),
            run_id.clone(),
        )
        .await?;
    script.send(0).map_err(|_| "the script was not followed")?;
    world.prepared(&launched).await?;
    assert_ne!(world.status(&run_id).await?, "failed");
    let after = world.thread(&launched.thread_id).await?;
    assert_eq!(after["worktreePath"], before["worktreePath"]);
    assert_eq!(after["branch"], before["branch"]);
    assert_eq!(std::fs::read_to_string(made.join("draft.txt"))?, "mine");
    let worktrees = git(&world.repository(), &["worktree", "list"])?;
    assert_eq!(worktrees.lines().count(), 2);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_waits_for_the_worktree_and_never_runs_without_it() -> Outcome {
    let world = world(true).await?;
    let message = |thread_id: &ThreadId| {
        serde_json::from_value::<Command>(json!({
            "type": "message.dispatch",
            "commandId": format!("command:message:{thread_id}"),
            "threadId": thread_id,
            "messageId": format!("message:{thread_id}"),
            "text": "Add a login page",
            "attachments": [],
            "modelSelection": { "instanceId": "replay", "model": "default" },
            "dispatchMode": { "type": "start_immediately" },
            "createdBy": "user",
            "creationSource": "web",
        }))
    };
    let strategy = json!({ "type": "worktree", "baseRef": "main" });

    let gate = world.gate();
    let launched = world.launch_as("made", strategy.clone(), false).await?;
    let command = message(&launched.thread_id)?;
    let dispatcher = world.dispatcher.clone();
    let sent = tokio::spawn(async move { dispatcher.dispatch(command).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!sent.is_finished());
    gate.send(true)?;
    sent.await??;
    let thread = world.thread(&launched.thread_id).await?;
    assert!(worktree(&thread)?.exists());

    let gate = world.gate();
    let launched = world.launch_as("refused", strategy, false).await?;
    gate.send(false)?;
    let refused = world
        .dispatcher
        .dispatch(message(&launched.thread_id)?)
        .await;
    let error = refused.err().ok_or("the message was taken")?;
    let told = error.receipt_message();
    assert!(
        told.contains("This thread's worktree could not be created, so it will not run in the project's own checkout.")
            && told.contains("The disk is full."),
        "{told}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_that_cannot_be_made_is_refused_before_the_launch() -> Outcome {
    let world = world(false).await?;
    git(&world.repository(), &["branch", "feature"])?;
    let check = async |project: &str, base_ref: &str, branch: Option<&str>| {
        let mut strategy = json!({ "type": "worktree", "baseRef": base_ref });
        if let Some(branch) = branch {
            strategy["branch"] = json!(branch);
        }
        let strategy: WorkspaceStrategy = serde_json::from_value(strategy)?;
        let checked = world
            .launches
            .check_worktree_base(&ProjectId::new(project)?, &strategy, None)
            .await;
        Outcome::Ok(checked.err().map(|error| {
            assert!(error.not_accepted);
            (error.operation, error.detail)
        }))
    };
    for (project, base_ref, branch) in [
        ("project-1", "main", None),
        ("project-1", "main", Some("new")),
        ("project-1", "main", Some("features/new")),
        // What stands under a temporary name is made way for.
        ("project-1", "main", Some("vanish/0a1b2c3d")),
        ("project-1", ":/first", None),
        ("unknown", "main", None),
    ] {
        assert_eq!(check(project, base_ref, branch).await?, None);
    }
    let refused = [
        (
            check("plain", "main", None).await?,
            "ThreadLaunchNotRepositoryError",
            "is not a Git repository.",
        ),
        (
            check("project-1", "gone", None).await?,
            "ThreadLaunchBaseRefError",
            "Base ref \"gone\" does not resolve to a commit in project \"Demo\"",
        ),
        (
            check("project-1", "main", Some("feature")).await?,
            "ThreadLaunchBranchExistsError",
            "Branch \"feature\" already exists in project \"Demo\".",
        ),
        (
            check("project-1", "main", Some("feature/login")).await?,
            "ThreadLaunchBranchConflictError",
            "Branch \"feature/login\" cannot be created in project \"Demo\": branch \"feature\" exists.",
        ),
    ];
    for (answer, operation, detail) in refused {
        let (told, why) = answer.ok_or(operation)?;
        assert_eq!(told, operation);
        assert!(why.contains(detail), "{why}");
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_without_a_base_branch_gets_the_plain_folder_or_is_asked() -> Outcome {
    let world = world(false).await?;
    let resolve = async |project: &str, strategy: Value| {
        let input = serde_json::from_value(json!({
            "commandId": "command:client",
            "projectId": project,
            "title": "Add login",
            "modelSelection": { "instanceId": "replay", "model": "default" },
            "runtimeMode": "full-access",
            "interactionMode": "default",
            "workspaceStrategy": strategy,
        }))?;
        let resolved = world
            .launches
            .resolve_client_workspace_strategy(&input)
            .await;
        Outcome::Ok(match resolved {
            Ok(strategy) => serde_json::to_value(strategy)?,
            Err(error) => json!(error.operation),
        })
    };
    let bare = json!({ "type": "worktree" });
    assert_eq!(
        resolve("project-1", bare.clone()).await?,
        "ThreadLaunchBaseRefRequiredError"
    );
    assert_eq!(resolve("plain", bare).await?, json!({ "type": "root" }));
    let based = json!({ "type": "worktree", "baseRef": "main", "plainProjectBaseRef": "HEAD" });
    assert_eq!(
        resolve("project-1", based).await?,
        json!({ "type": "worktree", "baseRef": "main" })
    );
    Ok(())
}

/// The project folder of a task folder can be a plain folder without snapshots; the
/// repositories beside it have theirs.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_folder_without_snapshots_of_its_own_restores_its_repositories() -> Outcome {
    let fixture = Fixture::load("decisions")?;
    let name =
        "checkpoint:scope:checkpoint-scope%3Athread%3Aruntime-non-git-rewind%3Aname%3Aroot:name:1";
    let command_id = format!("non-git-files-{name}-true");
    let case = fixture
        .cases
        .iter()
        .find(|case| case["command"]["commandId"] == command_id)
        .ok_or("the recorded rewind")?;
    for linked in [false, true] {
        let world = world(false).await?;
        let root = world.folder.path().join("task");
        let project = root.join("plain");
        std::fs::create_dir_all(&project)?;
        let path = |path: &Path| path.to_string_lossy().into_owned();
        let repository = path(&world.library());
        let mut decision = fixture.decision(case)?;
        let state = &mut decision.state;
        state.threads[0].worktree_path = Some(path(&project));
        let mut scope = state.checkpoint_scopes[0].clone();
        state.checkpoint_scopes[0].cwd = path(&project);
        scope.id = CheckpointScopeId::new("scope:library")?;
        scope.cwd = path(&root.join("library"));
        scope.repository_path = Some(repository.clone());
        let mut snapshot = state.checkpoints[0].clone();
        snapshot.id = CheckpointId::new("checkpoint:library")?;
        snapshot.scope_id = scope.id.clone();
        snapshot.run_id = None;
        snapshot.ordinal_within_scope = 1;
        snapshot.status = OrchestrationV2CheckpointStatus::Ready;
        state.checkpoint_scopes.push(scope);
        state.checkpoints.push(snapshot);
        let folder = TaskFolder {
            root: path(&root),
            project_id: ProjectId::new("plain")?,
            project_root: path(&world.folder.path().join("plain")),
            anchor: path(world.folder.path()),
            project_path: path(&project),
            project_is_worktree: !linked,
            repositories: vec![TaskFolderRepository {
                repository_path: repository,
                worktree_path: path(&root.join("library")),
                name: "library".to_owned(),
            }],
            base_branch: None,
        };
        world.records.put_task_folder(&folder, &path(&root))?;
        let records = decision.state;
        world
            .env
            .store
            .transact(move |tx| tx.load(&records))
            .await?;
        let answer = world.dispatcher.dispatch(decision.command).await;
        if linked {
            let asked = answer?;
            assert!(
                asked
                    .stored_events
                    .iter()
                    .any(|stored| stored.event.event_type() == "checkpoint.rollback-requested")
            );
        } else {
            let error = answer.err().ok_or("the rewind was taken")?;
            let told = error.receipt_message();
            assert!(told.contains("is missing and cannot be restored"), "{told}");
        }
    }
    Ok(())
}
