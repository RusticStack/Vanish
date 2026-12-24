//! Projects and thread moves over a real store and the real dispatcher. The settings and the rest
//! of the server are doubles. Clones come from a repository on disk.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use vanish_contracts::{
    CommandId, DateTimeUtc, OrchestrationV2AppThread, Project, ProjectCloneStartInput,
    ProjectCreateNewInput, ProjectId, ProjectMutation, ProjectMutationProjectCreate, ThreadId,
    ThreadsMoveWorkspaceInput,
};
use vanish_core::Env;
use vanish_core::dispatch::Dispatcher;
use vanish_core::ids::RandomIds;
use vanish_core::model::{BoxFuture, Clock, DomainEvent, Write};
use vanish_core::sessions::Sessions;
use vanish_core::store::{Store, reads};
use vanish_core::streams::Live;
use vanish_core::testing::{FixedSettings, Fixture, decode, empty_store};
use vanish_git::{DriverPaths, Git, GitDriver, GitOptions};
use vanish_github::clone::{ClonePhase, CloneTracker};
use vanish_github::source::SourceControl;
use vanish_github::{GhProgram, GitHub};
use vanish_projects::{
    Deps, Enrichment, Host, ProjectError, ProjectSettings, Projects, Workspaces, new_project,
    project_change,
};
use vanish_workspace::git::GitRequest;
use vanish_workspace::paths;

/// One minute later at every look, so that the order of what happens shows in the times.
struct Ticking(AtomicU64);

impl Clock for Ticking {
    fn now(&self) -> DateTimeUtc {
        let minutes = self.0.fetch_add(1, Ordering::SeqCst);
        DateTimeUtc::from_epoch_millis(1_790_000_000_000 + i64::try_from(minutes).unwrap() * 60_000)
            .unwrap()
    }
}

#[derive(Default)]
struct Settings(Mutex<HashMap<String, Value>>);

impl ProjectSettings for Settings {
    fn overrides(&self, project: &ProjectId) -> Result<Option<Value>, String> {
        Ok(self.0.lock().unwrap().get(project.as_str()).cloned())
    }

    fn change_overrides(
        &self,
        project: &ProjectId,
        change: Box<dyn FnOnce(Option<&Value>) -> Value + Send>,
    ) -> Result<(), String> {
        let mut all = self.0.lock().unwrap();
        let next = change(all.get(project.as_str()));
        all.insert(project.to_string(), next);
        Ok(())
    }

    fn remove_overrides(&self, project: &ProjectId) -> Result<(), String> {
        self.0.lock().unwrap().remove(project.as_str());
        Ok(())
    }
}

#[derive(Default)]
struct Server {
    held: Mutex<HashSet<ThreadId>>,
    tasks: Mutex<Vec<(Vec<ThreadId>, ProjectId)>>,
    cloned: Mutex<Vec<String>>,
}

impl Host for Server {
    fn enrich<'a>(&'a self, workspace_root: &'a str) -> BoxFuture<'a, Enrichment> {
        Box::pin(async move {
            (
                None,
                Some(format!("{}.svg", paths::basename(workspace_root))),
            )
        })
    }

    fn forget(&self, _: &[&str]) {}

    fn is_managed_worktree(&self, path: &str) -> bool {
        path.contains("worktrees")
    }

    fn workspace_is_held(&self, thread: &ThreadId) -> bool {
        self.held.lock().unwrap().contains(thread)
    }

    fn move_thread_tasks<'a>(
        &'a self,
        threads: &'a [ThreadId],
        project: &'a ProjectId,
    ) -> BoxFuture<'a, Result<(), String>> {
        let moved = (threads.to_vec(), project.clone());
        self.tasks.lock().unwrap().push(moved);
        Box::pin(async { Ok(()) })
    }

    fn cloned<'a>(&'a self, workspace_root: &'a str) -> BoxFuture<'a, ()> {
        self.cloned.lock().unwrap().push(workspace_root.to_owned());
        Box::pin(async {})
    }
}

/// `git` for the folders the server makes itself.
struct Plain;

impl vanish_workspace::git::Git for Plain {
    fn run(&self, request: &GitRequest<'_>, stdout: &mut dyn FnMut(&[u8])) -> std::io::Result<i32> {
        let out = Process::new("git")
            .current_dir(request.cwd)
            .args(request.args)
            .output()?;
        stdout(&out.stdout);
        Ok(out.status.code().unwrap_or(-1))
    }
}

struct World {
    dir: TempDir,
    store: Store,
    settings: Arc<Settings>,
    server: Arc<Server>,
    git: Git,
    projects: Projects,
    workspaces: Workspaces,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let store = empty_store(dir.path(), "store").await.unwrap();
    let clock = Arc::new(Ticking(AtomicU64::new(0)));
    let env = Env {
        store: store.clone(),
        ids: Arc::new(RandomIds::new(Arc::clone(&clock) as _)),
        clock,
        settings: Arc::new(FixedSettings(Arc::new(
            serde_json::from_value(json!({})).unwrap(),
        ))),
    };
    let sessions = Sessions::new(env.clone(), Arc::new(Live::default()), Vec::new());
    let (settings, server) = (Arc::new(Settings::default()), Arc::new(Server::default()));
    // A person's name for commits, and nothing of this machine's own Git settings.
    let config = dir.path().join("gitconfig");
    std::fs::write(&config, "[user]\n name = A\n email = a@example.com\n").unwrap();
    let git = Git::new(GitOptions {
        env: vec![("GIT_CONFIG_GLOBAL".into(), Some(config.into()))],
        ..GitOptions::default()
    });
    let projects = Projects::new(Deps {
        store: store.clone(),
        commands: Arc::new(Dispatcher::new(env, sessions)),
        settings: Arc::clone(&settings) as _,
        host: Arc::clone(&server) as _,
        git: git.clone(),
        home: paths::text(dir.path()),
    });
    let base = paths::text(&dir.path().join("data"));
    std::fs::create_dir(&base).unwrap();
    let runtime = tokio::runtime::Handle::current();
    let workspaces = Workspaces::new(projects.clone(), Arc::new(Plain), base, runtime);
    World {
        dir,
        store,
        settings,
        server,
        git,
        projects,
        workspaces,
    }
}

fn id<T: serde::de::DeserializeOwned>(text: &str) -> T {
    serde_json::from_value(json!(text)).unwrap()
}

fn git(cwd: &Path, args: &[&str]) {
    let out = Process::new("git")
        .current_dir(cwd)
        .args(["-c", "user.name=A", "-c", "user.email=a@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn detail(error: &ProjectError) -> &str {
    match error {
        ProjectError::Invalid { detail, .. } => detail,
        other => panic!("not a broken rule: {other:?}"),
    }
}

impl World {
    fn folder(&self, name: &str) -> String {
        let path = self.path(name);
        std::fs::create_dir_all(&path).unwrap();
        paths::text(&path)
    }

    /// Written with the system's own separators, as every path the server gives out.
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name).components().collect()
    }

    fn input(&self, name: &str) -> ProjectMutationProjectCreate {
        new_project(
            id(&format!("create-{name}")),
            id(name),
            name.to_uppercase(),
            paths::text(&self.path(name)),
        )
    }

    async fn add(&self, name: &str) -> Project {
        self.folder(name);
        self.projects.create(self.input(name)).await.unwrap()
    }

    /// Writes a new thread with its event.
    async fn thread(&self, name: &str, project: &str, change: Value) -> ThreadId {
        let mut event = Fixture::load("writes").unwrap().cases[0]["events"][0].clone();
        event["id"] = json!(format!("event:{name}"));
        event["threadId"] = json!(name);
        let thread = event["payload"].as_object_mut().unwrap();
        for (key, value) in [
            ("id", json!(name)),
            ("title", json!(name)),
            ("projectId", json!(project)),
            ("activeProviderThreadId", Value::Null),
            (
                "lineage",
                json!({"parentThreadId": null, "relationshipToParent": null, "rootThreadId": name}),
            ),
        ] {
            thread.insert(key.to_owned(), value);
        }
        for (key, value) in change.as_object().unwrap() {
            thread.insert(key.clone(), value.clone());
        }
        let events: Vec<DomainEvent> = vec![decode(&event, "event").unwrap()];
        let write = Write {
            events,
            ..Write::default()
        };
        self.store
            .transact(move |tx| tx.write(write))
            .await
            .unwrap();
        id(name)
    }

    async fn stored(&self, thread: &ThreadId) -> OrchestrationV2AppThread {
        let thread = thread.clone();
        self.store
            .read(move |conn| reads::thread(conn, &thread))
            .await
            .unwrap()
            .unwrap()
    }

    async fn sql(&self, sql: &'static str) {
        self.store
            .transact(move |tx| Ok(tx.conn().execute_batch(sql)?))
            .await
            .unwrap();
    }

    async fn move_to(
        &self,
        thread: &ThreadId,
        target: Value,
    ) -> Result<vanish_contracts::ThreadsMoveWorkspaceOutput, String> {
        let input: ThreadsMoveWorkspaceInput =
            serde_json::from_value(json!({ "threadId": thread, "target": target })).unwrap();
        self.workspaces
            .move_workspace(input)
            .await
            .map_err(|error| error.reason)
    }

    fn source(&self) -> SourceControl {
        let driver = GitDriver::new(
            self.git.clone(),
            DriverPaths {
                worktrees_dir: self.path("worktrees"),
                home_dir: self.dir.path().to_owned(),
            },
        );
        SourceControl::new(GitHub::new(GhProgram::default()), self.git.clone(), driver)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_is_one_project() {
    let world = world().await;
    let missing = world.projects.create(world.input("one")).await.unwrap_err();
    assert_eq!(
        missing.to_string(),
        "Project operation 'normalize-workspace' failed for one."
    );

    let mut input = world.input("one");
    input.create_workspace_root_if_missing = Some(true);
    input.scripts = Some(
        serde_json::from_value(json!([{
            "id": "test", "name": "Test", "command": "cargo test", "icon": "test",
            "runOnWorktreeCreate": false,
        }]))
        .unwrap(),
    );
    let made = world.projects.create(input.clone()).await.unwrap();
    assert_eq!(made.favicon_path, Some(Some("one.svg".to_owned())));
    let saved = world.settings.overrides(&made.id).unwrap().unwrap();
    assert_eq!(saved["defaultProjectScripts"][0]["id"], "test");
    let again = world.projects.create(input).await.unwrap();
    assert_eq!(again.created_at, made.created_at, "the same command once");

    let mut other = world.input("two");
    other.workspace_root = if cfg!(windows) {
        made.workspace_root.to_uppercase()
    } else {
        format!("{}/", made.workspace_root)
    };
    for _ in 0..2 {
        // The second time the answer comes from the receipt.
        let taken = world.projects.create(other.clone()).await.unwrap_err();
        let ProjectError::Conflict {
            conflicting_project_id,
            ..
        } = taken
        else {
            panic!("{taken:?}");
        };
        assert_eq!(conflicting_project_id, made.id);
    }
    let (found, new) = world.projects.bootstrap(other).await.unwrap();
    assert_eq!((found.id, new), (made.id.clone(), false));

    // Settings sent with a change that is refused do not stay.
    let mut change = project_change(id("bad-script"), made.id.clone());
    change.auto_pull = Some(true);
    change.scripts = Some(
        serde_json::from_value(json!([{
            "id": "Not Allowed", "name": "x", "command": "x", "icon": "play",
            "runOnWorktreeCreate": false,
        }]))
        .unwrap(),
    );
    for _ in 0..2 {
        let refused = world.projects.update(change.clone()).await.unwrap_err();
        assert!(
            detail(&refused).starts_with("Script IDs must be"),
            "{refused}"
        );
    }
    assert_eq!(world.settings.overrides(&made.id).unwrap(), Some(saved));
}

#[tokio::test(flavor = "multi_thread")]
async fn tracked_folders_follow_the_rules() {
    let world = world().await;
    world.folder("area/app");
    let (docs, gone) = (world.folder("docs"), paths::text(&world.path("gone")));
    let mut input = world.input("app");
    input.workspace_root = world.folder("area/app");
    let app = world.projects.create(input).await.unwrap();

    let track = async |command: &str, folders: &[&str], untrack: &[&str]| {
        let mut change = project_change(id(command), app.id.clone());
        let folders: Vec<Value> = folders
            .iter()
            .map(|path| json!({ "path": path, "name": "x" }))
            .collect();
        change.track_folders = Some(serde_json::from_value(json!(folders)).unwrap());
        change.untrack_folders = Some(untrack.iter().map(|path| (*path).to_owned()).collect());
        world.projects.update(change).await
    };
    let area = world.folder("area");
    let refusals = [
        (
            "relative",
            "docs".to_owned(),
            "Tracked folder 'docs' must be an absolute path.".to_owned(),
        ),
        (
            "own",
            app.workspace_root.clone(),
            "The project's own folder is always part of it; track other folders.".to_owned(),
        ),
        (
            "around",
            area.clone(),
            format!("Tracked folder '{area}' contains the project's own folder."),
        ),
        (
            "gone",
            gone.clone(),
            format!("'{gone}' is not a folder on this machine."),
        ),
    ];
    for (command, folder, text) in refusals {
        let refused = track(command, &[&folder], &[]).await.unwrap_err();
        assert_eq!(detail(&refused), text);
    }
    let twice = track("twice", &[&docs, &docs], &[]).await.unwrap_err();
    assert_eq!(
        detail(&twice),
        format!("Tracked folder '{docs}' is listed twice.")
    );

    let tracked = |project: &Project| -> Vec<(String, Option<bool>)> {
        let folders = project.tracked_folders.clone().unwrap();
        folders
            .into_iter()
            .map(|f| (f.path, f.discovered))
            .collect()
    };
    let added = track("add", &[&docs], &[]).await.unwrap();
    assert_eq!(tracked(&added), [(docs.clone(), None)]);
    // It may go missing afterwards without blocking other changes.
    std::fs::remove_dir(&docs).unwrap();
    let more = world.folder("more");
    let added = track("more", &[&docs, &more], &[]).await.unwrap();
    assert_eq!(
        tracked(&added),
        [(docs.clone(), None), (more.clone(), None)]
    );

    // A repository that appears inside the project is found when a client looks at the list.
    let inner = world.folder("area/app/inner");
    git(Path::new(&inner), &["init", "--quiet"]);
    git(
        Path::new(&inner),
        &["commit", "--quiet", "--allow-empty", "-m", "start"],
    );
    assert!(world.projects.sync_folders(&app.id).await.unwrap());
    assert!(
        !world.projects.sync_folders(&app.id).await.unwrap(),
        "not again so soon"
    );
    let found = world.projects.get(&app.id).await.unwrap().unwrap();
    assert_eq!(
        tracked(&found),
        [
            (inner.clone(), Some(true)),
            (docs.clone(), None),
            (more.clone(), None)
        ]
    );
    let removed = track("remove", &[], &[&docs, &more]).await.unwrap();
    assert_eq!(tracked(&removed), [(inner, Some(true))]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_of_worktrees_is_no_project() {
    let world = world().await;
    let root = PathBuf::from(world.folder("repo"));
    git(&root, &["init", "--quiet", "--bare", ".bare"]);
    std::fs::write(root.join(".git"), "gitdir: ./.bare\n").unwrap();
    // Without a worktree inside it is just a repository nobody has checked out yet.
    assert!(world.projects.create(world.input("repo")).await.is_ok());
    world
        .projects
        .mutate(
            serde_json::from_value(json!({
                "type": "project.delete", "commandId": "away", "projectId": "repo",
            }))
            .unwrap(),
            &CloneTracker::new(world.source()),
        )
        .await
        .unwrap();
    git(
        &root,
        &[
            "worktree", "add", "--quiet", "--orphan", "-b", "main", "main",
        ],
    );
    let mut input = world.input("again");
    input.workspace_root = paths::text(&root);
    let refused = world.projects.create(input).await.unwrap_err();
    assert!(
        detail(&refused).contains("holds a repository's worktrees"),
        "{refused}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_goes_after_its_threads() {
    let world = world().await;
    let project = world.add("app").await;
    let first = world
        .thread(
            "first",
            "app",
            json!({ "createdAt": "2026-09-01T10:00:00.000Z" }),
        )
        .await;
    let second = world
        .thread(
            "second",
            "app",
            json!({
                "createdAt": "2026-09-02T10:00:00.000Z", "archivedAt": "2026-09-03T10:00:00.000Z",
            }),
        )
        .await;
    let snapshot = world
        .store
        .read(|conn| reads::latest_sequence(conn, None))
        .await
        .unwrap();
    let late = world.thread("late", "app", json!({})).await;
    world
        .settings
        .change_overrides(
            &project.id,
            Box::new(|_| json!({ "defaultAutoPull": true, "worktreeCleanup": { "mode": "off" } })),
        )
        .unwrap();

    let clones = CloneTracker::new(world.source());
    let delete = async |command: &str, more: Value| {
        let mut mutation =
            json!({ "type": "project.delete", "commandId": command, "projectId": "app" });
        for (key, value) in more.as_object().unwrap() {
            mutation[key] = value.clone();
        }
        let mutation: ProjectMutation = serde_json::from_value(mutation).unwrap();
        world.projects.mutate(mutation, &clones).await
    };
    let full = delete("plain", json!({})).await.unwrap_err();
    assert_eq!(full.message, "Project app is not empty.");
    let expected = json!({
        "force": true, "expectedThreadIds": [first], "snapshotSequence": snapshot,
    });
    let changed = delete("early", expected).await.unwrap_err();
    assert_eq!(
        changed.message,
        "The project has new threads since removal was confirmed. Review them and try again."
    );
    assert_eq!(changed.cause.unwrap()["name"], "ProjectInvalidError");
    assert!(
        world.stored(&first).await.deleted_at.is_none(),
        "nothing went"
    );

    let gone = delete("really", json!({ "force": true })).await.unwrap();
    assert!(gone.deleted_at.is_some());
    let mut deleted = Vec::new();
    for thread in [&first, &second, &late] {
        deleted.push(world.stored(thread).await.deleted_at.unwrap());
    }
    assert!(deleted[1] < deleted[0], "the newer one first");
    let receipt: CommandId = id("really:delete-thread:first");
    let receipt = world
        .store
        .read(move |conn| reads::receipt(conn, &receipt))
        .await
        .unwrap();
    assert!(receipt.is_some());
    assert_eq!(
        world.settings.overrides(&project.id).unwrap(),
        Some(json!({ "worktreeCleanup": { "mode": "off" }, "providerInstances": {} }))
    );

    let repeated = delete("really", json!({ "force": true })).await.unwrap();
    assert_eq!(repeated.deleted_at, gone.deleted_at);
    let other = delete("other", json!({})).await.unwrap_err();
    assert_eq!(other.cause.unwrap()["name"], "ProjectNotFoundError");
    let mut back = world.input("app");
    back.command_id = id("back");
    let refused = world.projects.create(back).await.unwrap_err();
    assert_eq!(
        detail(&refused),
        "Project 'app' already exists and cannot be created twice."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clone_settles_on_its_subdirectory() {
    let world = world().await;
    let origin = PathBuf::from(world.folder("origin"));
    std::fs::create_dir_all(origin.join("packages/web")).unwrap();
    std::fs::write(origin.join("packages/web/index.html"), "hello").unwrap();
    git(&origin, &["init", "--quiet"]);
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "--quiet", "-m", "start"]);

    let source = world.source();
    let clones = CloneTracker::new(source.clone());
    let target = paths::text(&world.path("copy"));
    let input: ProjectCloneStartInput = serde_json::from_value(json!({
        "projectId": "copy", "title": "Copy", "createdAt": "2026-09-01T10:00:00.000Z",
        "remoteUrl": paths::text(&origin), "destinationPath": target,
        "subdirectory": "packages/web",
    }))
    .unwrap();
    let started = world
        .projects
        .start_clone(input, &source, &clones)
        .await
        .unwrap();
    assert_eq!(
        (started.project_id.as_str(), &started.cwd),
        ("copy", &target)
    );

    let mut changes = clones.subscribe();
    let ended = changes.wait_for(|all| all.iter().all(|c| c.phase != ClonePhase::Running));
    let ended = tokio::time::timeout(Duration::from_secs(60), ended)
        .await
        .expect("the clone ends")
        .unwrap()
        .clone();
    assert_eq!(ended[0].phase, ClonePhase::Done, "{:?}", ended[0].error);
    let project = world.projects.get(&id("copy")).await.unwrap().unwrap();
    let nested = paths::join(&target, "packages/web");
    assert_eq!(project.workspace_root, nested);
    assert_eq!(*world.server.cloned.lock().unwrap(), [nested]);

    // One that leads out of the checkout, or is not there, leaves the project on the checkout.
    for (name, subdirectory) in [("up", "../origin"), ("none", "nowhere")] {
        let made = world.add(name).await;
        let settled = world
            .projects
            .finish_clone(
                made.id,
                made.workspace_root.clone(),
                Some(subdirectory.to_owned()),
            )
            .await
            .unwrap();
        assert_eq!(settled.workspace_root, made.workspace_root);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_moves_once_its_work_is_done() {
    let world = world().await;
    let (from, to) = (world.add("from").await, world.add("to").await);
    let thread = world.thread("chat", "from", json!({})).await;
    let to_project = json!({ "type": "project", "projectId": to.id });

    let busy = "Finish or stop the thread's current work before moving it.";
    world.server.held.lock().unwrap().insert(thread.clone());
    assert_eq!(
        world
            .move_to(&thread, to_project.clone())
            .await
            .unwrap_err(),
        busy
    );
    world.server.held.lock().unwrap().clear();
    world
        .sql(
            "INSERT INTO runs (id, thread_id, ordinal, status, body)
              VALUES ('run', 'chat', 1, 'running', '{}')",
        )
        .await;
    assert_eq!(
        world
            .move_to(&thread, to_project.clone())
            .await
            .unwrap_err(),
        busy
    );
    world.sql("DELETE FROM runs").await;

    let moved = world.move_to(&thread, to_project).await.unwrap();
    assert_eq!(
        (&moved.project_id, &moved.cwd),
        (&to.id, &to.workspace_root)
    );
    assert_eq!(world.stored(&thread).await.project_id, to.id);
    assert_eq!(
        *world.server.tasks.lock().unwrap(),
        [(vec![thread.clone()], to.id.clone())]
    );

    let elsewhere = world.folder("elsewhere");
    let moved = world
        .move_to(
            &thread,
            json!({ "type": "directory", "path": "~/elsewhere" }),
        )
        .await
        .unwrap();
    assert_eq!(moved.cwd, paths::real_path(&elsewhere).unwrap());
    assert_eq!(world.stored(&thread).await.worktree_path, Some(moved.cwd));
    let relative = json!({ "type": "directory", "path": "elsewhere" });
    assert_eq!(
        world.move_to(&thread, relative).await.unwrap_err(),
        "Enter an absolute path on the thread's machine."
    );

    // Only a project whose folder is gone is given another one.
    let rooted = world.thread("rooted", "from", json!({})).await;
    let repair = json!({ "type": "project-directory", "path": elsewhere });
    assert_eq!(
        world.move_to(&rooted, repair.clone()).await.unwrap_err(),
        "The project directory is available. Reopen the thread and try again."
    );
    std::fs::remove_dir(&from.workspace_root).unwrap();
    let repaired = world.move_to(&rooted, repair).await.unwrap();
    assert_eq!(repaired.cwd, elsewhere);
    let from = world.projects.get(&from.id).await.unwrap().unwrap();
    assert_eq!(from.workspace_root, elsewhere);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_without_a_project_becomes_one() {
    let world = world().await;
    world.add("app").await;
    let thread = world
        .thread("chat", "app", json!({ "title": "Tidy my notes" }))
        .await;
    let moved = world
        .move_to(&thread, json!({ "type": "scratch" }))
        .await
        .unwrap();
    let scratch = world
        .projects
        .get(&moved.project_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(scratch.title, "No project");
    let icon = serde_json::to_value(&scratch).unwrap()["projectIcon"].take();
    assert_eq!(icon["name"], "message-square-dashed");
    assert!(moved.cwd.contains("tidy-my-notes"), "{}", moved.cwd);
    assert_eq!(
        world.workspaces.ensure_scratch().await.unwrap().project_id,
        scratch.id
    );
    let companion = world
        .thread(
            "companion",
            scratch.id.as_str(),
            json!({ "worktreePath": moved.cwd }),
        )
        .await;

    let input = || serde_json::from_value(json!({ "threadId": thread })).unwrap();
    let made = world.workspaces.promote(input()).await.unwrap().project_id;
    let project = world.projects.get(&made).await.unwrap().unwrap();
    assert_eq!(
        (project.title.as_str(), &project.workspace_root),
        ("Tidy my notes", &moved.cwd)
    );
    for thread in [&thread, &companion] {
        assert_eq!(world.stored(thread).await.project_id, made);
    }
    let again = world.workspaces.promote(input()).await.unwrap();
    assert_eq!(
        again.project_id, made,
        "a second try finds the first one's project"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_project_starts_with_a_commit() {
    let world = world().await;
    let made = world
        .workspaces
        .create_new(ProjectCreateNewInput {
            name: "My Site".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(made.commit_error, None);
    git(Path::new(&made.workspace_root), &["rev-parse", "HEAD"]);
    let project = world.projects.get(&made.project_id).await.unwrap().unwrap();
    assert_eq!(project.title, "My Site");

    // A thread's removed worktree is looked up in its project.
    let removed = paths::text(&world.path("worktrees/gone"));
    world
        .thread(
            "chat",
            made.project_id.as_str(),
            json!({
                "worktreePath": removed, "branch": "topic",
            }),
        )
        .await;
    assert_eq!(
        world.projects.workspace_scan_directory(&removed).await,
        made.workspace_root
    );
}
