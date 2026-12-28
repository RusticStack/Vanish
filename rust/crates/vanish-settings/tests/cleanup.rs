//! Storage cleanup on temporary folders with real Git, and a stand-in for the rest of the server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use vanish_contracts::{ServerSettingsPatch, StorageCleanupReport};
use vanish_git::Git;
use vanish_http::secrets::SecretStore;
use vanish_settings::cleanup::{
    self, CheckpointScope, Host, HostResult, PendingDeletion, Project, PullRequest,
    PullRequestQuery, Snapshot, StorageCleanup, Terminal, Thread,
};
use vanish_settings::paths::{DataPaths, ForeignFolders};
use vanish_settings::settings::Settings;

type OnHold = Box<dyn FnOnce(&mut Snapshot) + Send>;

#[derive(Default)]
struct Core {
    snapshot: Mutex<Snapshot>,
    /// Runs when cleanup takes its hold: something happening between the checks.
    on_hold: Mutex<Option<OnHold>>,
    pull_request: Mutex<Option<PullRequest>>,
    deleted_scopes: Mutex<Vec<String>>,
}

struct Stand(Arc<Core>);

impl Host for Stand {
    type Guard = ();

    async fn snapshot(&self) -> HostResult<Snapshot> {
        Ok(self.0.snapshot.lock().unwrap().clone())
    }

    async fn hold(&self, _folder: &Path) -> HostResult<()> {
        if let Some(run) = self.0.on_hold.lock().unwrap().take() {
            run(&mut self.0.snapshot.lock().unwrap());
        }
        Ok(())
    }

    async fn pull_request(&self, _query: &PullRequestQuery) -> HostResult<Option<PullRequest>> {
        Ok(self.0.pull_request.lock().unwrap().clone())
    }

    async fn worktree_changed(&self, _path: &Path) {}

    async fn delete_checkpoint_scopes(&self, ids: &[String]) -> HostResult<()> {
        self.0.deleted_scopes.lock().unwrap().extend_from_slice(ids);
        Ok(())
    }
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args([
            "-c",
            "protocol.file.allow=always",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn link_folder(link: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([link, target])
            .output()
            .unwrap();
        assert!(made.status.success());
    }
}

const DAY: i64 = 86_400_000;

fn now() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// An idle thread last active ten days ago.
fn thread(id: &str, worktree: &Path, branch: &str) -> Thread {
    Thread {
        id: id.into(),
        project_id: "p".into(),
        title: id.into(),
        branch: Some(branch.into()),
        worktree_path: Some(worktree.to_path_buf()),
        at_rest: true,
        activity_at: now() - 10 * DAY,
        updated_at: now() - 10 * DAY,
        root: id.into(),
        ..Thread::default()
    }
}

struct World {
    _temp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    project: PathBuf,
    worktree: PathBuf,
    paths: DataPaths,
    settings: Arc<Settings>,
    core: Arc<Core>,
    cleanup: StorageCleanup<Stand>,
}

impl World {
    /// A project with one linked worktree on branch `feature`, used by one old idle thread, and
    /// worktrees removed after a day without activity.
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = vanish_settings::files::dunce_canonicalize(temp.path()).unwrap();
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        git(&project, &["config", "core.autocrlf", "false"]);
        write(&project.join("file.txt"), "one\n");
        write(
            &project.join(".gitignore"),
            "*.log\nvendor/\nnode_modules/\n",
        );
        git(&project, &["add", "."]);
        git(&project, &["commit", "-qm", "first"]);

        let paths = DataPaths::new(root.join("data"));
        paths.ensure().unwrap();
        let worktree = paths.worktrees_dir.join("project").join("feature");
        std::fs::create_dir_all(worktree.parent().unwrap()).unwrap();
        git(
            &project,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feature",
                worktree.to_str().unwrap(),
            ],
        );

        let secrets = SecretStore::open(&paths.secrets_dir).unwrap();
        let settings = Arc::new(Settings::new(paths.settings_path.clone(), secrets));
        let core = Arc::new(Core::default());
        *core.snapshot.lock().unwrap() = Snapshot {
            projects: vec![Project {
                id: "p".into(),
                workspace_root: project.clone(),
                deleted: false,
            }],
            threads: vec![thread("t", &worktree, "feature")],
            ..Snapshot::default()
        };
        let foreign = ForeignFolders::detect(&home, &|_| None);
        let cleanup = StorageCleanup::new(
            Arc::new(Stand(Arc::clone(&core))),
            Git::default(),
            paths.clone(),
            Arc::clone(&settings),
            home.clone(),
            foreign,
        );
        let world = Self {
            _temp: temp,
            root,
            home,
            project,
            worktree,
            paths,
            settings,
            core,
            cleanup,
        };
        world.rules(json!({"worktreeAfterDays": 1}));
        world
    }

    fn patch(&self, patch: Value) {
        let patch: ServerSettingsPatch = serde_json::from_value(patch).unwrap();
        self.settings.update(&patch).unwrap();
    }

    /// Replaces the worktree rules.
    fn rules(&self, rules: Value) {
        let mut all = json!({
            "worktreeKeepWhen": "uncommitted-changes",
            "worktreeAfterDays": null,
            "worktreeSettledAfterDays": null,
            "worktreeOnMerge": false,
            "worktreeOnDelete": false,
            "worktreeUnchanged": false,
        });
        for (key, value) in rules.as_object().unwrap() {
            all[key] = value.clone();
        }
        self.patch(json!({"storageCleanup": all}));
    }

    fn edit(&self, change: impl FnOnce(&mut Snapshot)) {
        change(&mut self.core.snapshot.lock().unwrap());
    }

    fn thread(&self, change: impl FnOnce(&mut Thread)) {
        self.edit(|snapshot| change(&mut snapshot.threads[0]));
    }

    async fn sweep(&self) -> Arc<StorageCleanupReport> {
        self.cleanup.run_now().await.unwrap()
    }

    /// The reason of the one worktree entry about `path`.
    async fn reason(&self, path: &Path) -> String {
        let report = serde_json::to_value(self.sweep().await.as_ref()).unwrap();
        let wanted = path.display().to_string();
        let entry = report["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["path"] == wanted.as_str() && !entry["threadId"].is_null())
            .unwrap_or_else(|| panic!("no entry for {wanted}: {report}"));
        format!(
            "{}: {}",
            entry["outcome"].as_str().unwrap(),
            entry["reason"].as_str().unwrap()
        )
    }

    async fn kept(&self, reason: &str) {
        assert_eq!(self.reason(&self.worktree).await, format!("kept: {reason}"));
        assert!(self.worktree.join("file.txt").exists(), "{reason}");
    }

    async fn removed(&self, reason: &str) {
        assert_eq!(
            self.reason(&self.worktree).await,
            format!("removed: {reason}")
        );
        assert!(!self.worktree.exists(), "{reason}");
    }
}

#[tokio::test]
async fn an_old_idle_worktree_is_removed_and_its_branch_kept() {
    let world = World::new();
    world.removed("Inactive for 10 days").await;
    assert!(git(&world.project, &["branch", "--list", "feature"]).contains("feature"));
    assert!(world.project.join("file.txt").exists());
}

#[tokio::test]
async fn no_rule_means_nothing_happens() {
    let world = World::new();
    world.rules(json!({}));
    let report = world.sweep().await;
    assert!(report.entries.is_empty());
    assert!(world.worktree.exists());
}

#[tokio::test]
async fn activity_and_pending_work_keep_a_worktree() {
    let world = World::new();
    world.thread(|t| t.activity_at = now());
    world.kept("Inactive for 0 of 1 day").await;
    world.thread(|t| t.activity_at = now() - 10 * DAY);
    for busy in [
        |t: &mut Thread| t.active_run = true,
        |t: &mut Thread| t.at_rest = false,
        |t: &mut Thread| t.background_tasks = true,
        |t: &mut Thread| t.pending_request = true,
        |t: &mut Thread| t.queued_turn = true,
        |t: &mut Thread| t.held_for_limit_reset = true,
    ] {
        let mut before = None;
        world.thread(|t| {
            before = Some(t.clone());
            busy(t);
        });
        world.kept("Thread is running or has pending work").await;
        world.thread(|t| *t = before.unwrap());
    }
    world.thread(|t| t.settle_script_queued = true);
    world.kept("Settle script is queued").await;
    world.thread(|t| t.settle_script_queued = false);

    let inside = world.worktree.join("sub");
    world.edit(|s| {
        s.terminals = vec![Terminal {
            cwd: inside.clone(),
            worktree_path: None,
        }];
    });
    world.kept("Open terminal").await;
    world.edit(|s| {
        s.terminals.clear();
        s.live_session_dirs = vec![inside.clone()];
    });
    world.kept("Provider session is still open").await;
    world.edit(|s| {
        s.live_session_dirs.clear();
        s.task_folders = vec![world.worktree.clone()];
    });
    world.kept("Task folders are not cleaned up").await;
}

#[tokio::test]
async fn work_only_the_folder_holds_keeps_it() {
    let world = World::new();
    write(&world.worktree.join("new.txt"), "x");
    world.kept("Has uncommitted changes (1 file)").await;
    std::fs::remove_file(world.worktree.join("new.txt")).unwrap();

    write(&world.worktree.join("file.txt"), "changed\n");
    world.kept("Has uncommitted changes (1 file)").await;
    git(
        &world.worktree,
        &["update-index", "--assume-unchanged", "file.txt"],
    );
    world
        .kept("Has uncommitted changes hidden from git status (file.txt)")
        .await;
    git(
        &world.worktree,
        &["update-index", "--no-assume-unchanged", "file.txt"],
    );
    git(&world.worktree, &["checkout", "-q", "file.txt"]);

    write(
        &world.worktree.join("vendor/lib/.git/HEAD"),
        "ref: refs/heads/main\n",
    );
    world.kept("Contains a nested Git repository").await;
    std::fs::remove_dir_all(world.worktree.join("vendor")).unwrap();

    write(&world.worktree.join("debug.log"), "x");
    world.rules(json!({"worktreeAfterDays": 1, "worktreeKeepWhen": "any-local-files"}));
    world.kept("Has ignored files (debug.log)").await;
    std::fs::remove_file(world.worktree.join("debug.log")).unwrap();
    // Dependencies installed again are not local work.
    write(&world.worktree.join("node_modules/a/index.js"), "x");
    world.removed("Inactive for 10 days").await;
}

#[tokio::test]
async fn another_branch_a_detached_commit_or_a_paused_merge_keep_it() {
    let world = World::new();
    git(&world.worktree, &["checkout", "-q", "-b", "other"]);
    world.kept("Repository or branch changed").await;
    git(&world.worktree, &["checkout", "-q", "--detach"]);
    git(
        &world.worktree,
        &["commit", "-q", "--allow-empty", "-m", "only here"],
    );
    world.kept("Repository or branch changed").await;
    git(&world.worktree, &["checkout", "-q", "-f", "feature"]);
    let admin = git(&world.worktree, &["rev-parse", "--absolute-git-dir"]);
    write(
        &Path::new(&admin).join("MERGE_HEAD"),
        &git(&world.worktree, &["rev-parse", "HEAD"]),
    );
    world.kept("Repository or branch changed").await;
}

#[tokio::test]
async fn a_question_names_everything_that_goes_with_a_worktree() {
    let world = World::new();
    let git_program = Git::new(vanish_git::GitOptions::default());
    let losses = async |path: &Path, apart: &[&str]| {
        let apart: Vec<String> = apart.iter().map(|&name| name.to_owned()).collect();
        cleanup::losses(&git_program, path, &apart, &CancellationToken::new()).await
    };
    let worktree = &world.worktree;
    assert_eq!(losses(worktree, &[]).await, [""; 0]);
    // Its own branch keeps a commit; a detached HEAD does not.
    git(
        worktree,
        &["commit", "-q", "--allow-empty", "-m", "on the branch"],
    );
    assert_eq!(losses(worktree, &[]).await, [""; 0]);
    git(worktree, &["checkout", "-q", "--detach"]);
    git(
        worktree,
        &["commit", "-q", "--allow-empty", "-m", "only here"],
    );
    write(&worktree.join("new.txt"), "x");
    // Another checkout in it is asked about on its own.
    write(&worktree.join("libs/ui/new.txt"), "x");
    assert_eq!(
        losses(worktree, &["libs/ui"]).await,
        [
            "has commits that are on no branch",
            "has uncommitted changes (1 file)"
        ]
    );
    std::fs::remove_dir_all(worktree.join("libs")).unwrap();
    std::fs::remove_file(worktree.join("new.txt")).unwrap();
    git(worktree, &["checkout", "-q", "feature"]);

    let admin = PathBuf::from(git(worktree, &["rev-parse", "--absolute-git-dir"]));
    write(&admin.join("index.lock"), "");
    let unread = losses(worktree, &[]).await;
    assert!(
        unread.len() == 1
            && unread[0].starts_with("could not be checked (git: Git index is locked"),
        "{unread:?}"
    );
    let plain = world.root.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(
        losses(&plain, &[]).await,
        ["could not be checked (not a Git repository)"]
    );
    assert_eq!(losses(&world.root.join("gone"), &[]).await, [""; 0]);
}

#[tokio::test]
async fn only_linked_worktrees_inside_managed_folders_go() {
    let world = World::new();
    // Outside every managed folder.
    let outside = world.root.join("elsewhere");
    git(
        &world.project,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "outside",
            outside.to_str().unwrap(),
        ],
    );
    world.edit(|s| s.threads = vec![thread("t", &outside, "outside")]);
    assert_eq!(
        world.reason(&outside).await,
        "kept: Outside the managed worktree folder"
    );
    assert!(outside.exists());

    // A plain folder and a whole repository inside a managed folder are not linked worktrees.
    let plain = world.paths.worktrees_dir.join("plain");
    write(&plain.join("keep.txt"), "x");
    world.edit(|s| s.threads = vec![thread("t", &plain, "feature")]);
    assert_eq!(world.reason(&plain).await, "kept: Not a linked worktree");
    git(&plain, &["init", "-q", "-b", "feature"]);
    assert_eq!(world.reason(&plain).await, "kept: Not a linked worktree");
    assert!(plain.join("keep.txt").exists());

    // A link into a real worktree is not followed.
    let link = world.paths.worktrees_dir.join("link");
    link_folder(&link, &outside);
    world.edit(|s| s.threads = vec![thread("t", &link, "outside")]);
    assert_eq!(
        world.reason(&link).await,
        "kept: Worktree is a symbolic link"
    );
    assert!(outside.join("file.txt").exists());

    // A project checkout lives inside the worktree.
    world.edit(|s| {
        s.threads = vec![thread("t", &world.worktree, "feature")];
        s.projects.push(Project {
            id: "nested".into(),
            workspace_root: world.worktree.join("app"),
            deleted: false,
        });
    });
    world.kept("Contains a project checkout").await;
}

#[tokio::test]
async fn another_programs_folders_are_never_touched() {
    let world = World::new();
    let foreign = world.home.join(".t3").join("worktrees");
    std::fs::create_dir_all(&foreign).unwrap();
    let theirs = foreign.join("theirs");
    git(
        &world.project,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "theirs",
            theirs.to_str().unwrap(),
        ],
    );
    world.edit(|s| s.threads = vec![thread("t", &theirs, "theirs")]);
    // Naming it, or a folder that holds it, as the worktrees folder does not open it.
    for setting in [foreign.clone(), world.home.clone()] {
        world.patch(json!({"worktreesDirectory": setting}));
        assert_eq!(
            world.reason(&theirs).await,
            "kept: Outside the managed worktree folder"
        );
        assert!(theirs.join("file.txt").exists());
    }
}

#[tokio::test]
async fn what_happens_during_the_check_cancels_removal() {
    let world = World::new();
    let worktree = world.worktree.clone();
    *world.core.on_hold.lock().unwrap() = Some(Box::new(move |snapshot: &mut Snapshot| {
        snapshot.terminals.push(Terminal {
            cwd: worktree,
            worktree_path: None,
        });
    }));
    world.kept("Open terminal").await;
    world.edit(|s| s.terminals.clear());

    let late = world.worktree.join("late.txt");
    *world.core.on_hold.lock().unwrap() = Some(Box::new(move |_: &mut Snapshot| write(&late, "x")));
    world.kept("Has uncommitted changes (1 file)").await;
    std::fs::remove_file(world.worktree.join("late.txt")).unwrap();

    *world.core.on_hold.lock().unwrap() = Some(Box::new(|snapshot: &mut Snapshot| {
        snapshot.threads[0].activity_at = now();
    }));
    world
        .kept("Thread activity or shared worktree changed since check")
        .await;
}

#[tokio::test]
async fn deleted_threads_and_shared_worktrees() {
    let world = World::new();
    world.rules(json!({"worktreeOnDelete": true}));
    world.thread(|t| {
        t.deleted = true;
        t.pending_deletion = PendingDeletion::Running;
    });
    world.kept("Thread deletion is still pending").await;
    world.thread(|t| t.pending_deletion = PendingDeletion::None);
    // Another thread uses the folder and is no subagent of the deleted one.
    let other = thread("other", &world.worktree, "feature");
    world.edit(|s| s.threads.push(other));
    world.kept("No rules apply").await;
    world.rules(json!({"worktreeAfterDays": 1}));
    world.thread(|t| t.deleted = false);
    world.kept("Shared by 2 threads").await;
    world.edit(|s| {
        s.threads[1].parent = Some("t".into());
        s.threads[1].subagent = true;
        s.threads[1].root = "t".into();
    });
    world.removed("Inactive for 10 days").await;
}

#[tokio::test]
async fn merged_work_is_removed_and_unmerged_work_is_not() {
    let world = World::new();
    let remote = world.root.join("remote.git");
    git(
        &world.root,
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    );
    git(
        &world.project,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&world.project, &["push", "-q", "origin", "main"]);
    git(
        &world.worktree,
        &["commit", "-q", "--allow-empty", "-m", "work"],
    );
    write(&world.worktree.join("file.txt"), "two\n");
    git(&world.worktree, &["commit", "-qam", "more"]);
    let head = git(&world.worktree, &["rev-parse", "HEAD"]);
    world.rules(json!({"worktreeOnMerge": true}));
    world.kept("Not merged").await;
    let merged = |head_sha: &str| PullRequest {
        merged: true,
        head_ref: "feature".into(),
        base_ref: "main".into(),
        head_sha: Some(head_sha.into()),
    };
    // Merged, but an older head: the later commit is only here.
    *world.core.pull_request.lock().unwrap() = Some(merged(&"0".repeat(40)));
    world.kept("Not merged").await;
    *world.core.pull_request.lock().unwrap() = Some(merged(&head));
    world.removed("Pull request was merged").await;
}

#[tokio::test]
async fn unchanged_work_must_land_on_the_selected_primary() {
    let world = World::new();
    for name in ["origin", "forge"] {
        let bare = world.root.join(format!("{name}.git"));
        let url = bare.to_str().unwrap();
        git(&world.root, &["init", "-q", "--bare", "-b", "main", url]);
        git(&world.project, &["remote", "add", name, url]);
        git(&world.project, &["push", "-q", name, "main"]);
    }
    git(&world.project, &["config", "vanish.primaryRemote", "forge"]);
    git(&world.project, &["config", "vanish.mirrorRemote", "origin"]);
    write(&world.worktree.join("file.txt"), "work on a branch\n");
    git(&world.worktree, &["commit", "-qam", "work"]);
    git(&world.worktree, &["push", "-q", "origin", "feature:main"]);
    // Both the mirror and a stale local record of the primary's default point
    // at this commit. The live primary still has it on a feature branch only.
    git(&world.worktree, &["push", "-q", "forge", "feature"]);
    git(&world.project, &["remote", "set-head", "forge", "feature"]);
    world.thread(|t| t.archived = true);
    world.rules(json!({"worktreeUnchanged": true}));
    world.kept("Has commits beyond the default branch").await;

    let primary = git(&world.project, &["remote", "get-url", "forge"]);
    let mirror = git(&world.project, &["remote", "get-url", "origin"]);
    let retarget = |url: &str| {
        git(&world.project, &["remote", "set-url", "forge", url]);
    };
    retarget(&mirror);
    world
        .kept("Primary repository is unavailable or changed")
        .await;
    retarget(world.root.join("missing.git").to_str().unwrap());
    world.kept("Default branch is unavailable").await;
    retarget(&primary);

    git(&world.worktree, &["push", "-q", "forge", "feature:main"]);
    let project = world.project.clone();
    *world.core.on_hold.lock().unwrap() = Some(Box::new(move |_| {
        git(&project, &["config", "vanish.primaryRemote", "missing"]);
    }));
    world.kept("Primary repository changed since check").await;
    world
        .kept("Primary repository is unavailable or changed")
        .await;
    git(&world.project, &["config", "vanish.primaryRemote", "forge"]);
    world.removed("No commits beyond the default branch").await;
}

#[tokio::test]
async fn a_different_clone_or_a_missing_primary_cannot_vouch_for_an_old_checkout() {
    let world = World::new();
    world.thread(|t| t.archived = true);
    world.rules(json!({"worktreeUnchanged": true}));
    git(
        &world.project,
        &["config", "vanish.primaryRemote", "removed"],
    );
    world
        .kept("Primary repository is unavailable or changed")
        .await;
    git(
        &world.project,
        &["config", "--unset", "vanish.primaryRemote"],
    );
    let copy = world.root.join("different clone");
    git(
        &world.root,
        &["clone", "-q", "project", copy.to_str().unwrap()],
    );
    world.edit(|snapshot| snapshot.projects[0].workspace_root = copy);
    world
        .kept("Primary repository is unavailable or changed")
        .await;
}

#[tokio::test]
async fn scratch_folders_keep_their_files_unless_told_otherwise() {
    let world = World::new();
    let scratch = world.paths.scratch_dir.join("chat");
    write(&scratch.join("notes.txt"), "x");
    let mut chat = thread("t", &scratch, "unused");
    chat.branch = None;
    world.edit(|s| s.threads = vec![chat]);
    assert_eq!(
        world.reason(&scratch).await,
        "kept: Has local files (notes.txt)"
    );
    world.rules(json!({"worktreeAfterDays": 1, "worktreeKeepWhen": "tracked-changes"}));
    world.thread(|t| t.scheduled_task = true);
    assert_eq!(
        world.reason(&scratch).await,
        "kept: Thread has a scheduled task"
    );
    world.thread(|t| t.scheduled_task = false);
    write(&scratch.join("repo/.git/HEAD"), "ref: refs/heads/main\n");
    assert_eq!(
        world.reason(&scratch).await,
        "kept: Contains a nested Git repository"
    );
    std::fs::remove_dir_all(scratch.join("repo")).unwrap();
    // A link inside it is removed as a link; its target stays.
    let precious = world.root.join("precious");
    write(&precious.join("keep"), "x");
    link_folder(&scratch.join("link"), &precious);
    assert_eq!(
        world.reason(&scratch).await,
        "removed: Inactive for 10 days"
    );
    assert!(!scratch.exists());
    assert!(precious.join("keep").exists());
}

fn age(path: &Path) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(10 * 86_400))
        .unwrap();
}

#[tokio::test]
async fn only_old_logs_out_of_use_and_artifacts_are_removed() {
    let world = World::new();
    world.rules(json!({}));
    world.patch(json!({"storageCleanup": {"logsAfterDays": 1, "browserArtifactsAfterDays": 1}}));
    let logs = &world.paths.logs_dir;
    let outside = world.root.join("outside");
    let files = [
        logs.join("server.log"),
        logs.join("server.1.log"),
        logs.join("server.2.log"),
        logs.join("server.3.log"),
        logs.join("start.log"),
        world.paths.browser_artifacts_dir.join("shot.png"),
        outside.join("server.1.log"),
    ];
    for file in &files {
        write(file, "x");
        age(file);
    }
    write(&logs.join("server.1.log"), "x");
    link_folder(&logs.join("linked"), &outside);
    world.sweep().await;
    let left: Vec<bool> = files.iter().map(|file| file.exists()).collect();
    assert_eq!(left, [true, true, false, false, true, false, true]);
}

#[tokio::test]
async fn a_linked_log_folder_is_not_cleaned() {
    let world = World::new();
    world.rules(json!({}));
    world.patch(json!({"storageCleanup": {"browserArtifactsAfterDays": 1}}));
    let outside = world.root.join("outside");
    write(&outside.join("shot.png"), "x");
    age(&outside.join("shot.png"));
    std::fs::remove_dir(&world.paths.browser_artifacts_dir).unwrap();
    link_folder(&world.paths.browser_artifacts_dir, &outside);
    world.sweep().await;
    assert!(outside.join("shot.png").exists());
}

#[tokio::test]
async fn checkpoint_refs_of_deleted_threads_go() {
    let world = World::new();
    world.rules(json!({}));
    let head = git(&world.project, &["rev-parse", "HEAD"]);
    let prefix = |name: &str| format!("refs/vanish/orchestration-v2/checkpoints/{name}/ordinal/");
    for name in ["gone", "live", "forked"] {
        git(
            &world.project,
            &["update-ref", &format!("{}1", prefix(name)), &head],
        );
    }
    let scoped = |id: &str, deleted: bool| Thread {
        id: id.into(),
        project_id: "p".into(),
        deleted,
        checkpoint_scopes: vec![CheckpointScope {
            id: format!("scope-{id}"),
            ref_prefix: prefix(id),
            cwd: Some(world.project.clone()),
            repository_scoped: false,
        }],
        ..Thread::default()
    };
    let mut child = scoped("live", false);
    child.forked_from = Some("forked".into());
    world.edit(|s| s.threads = vec![scoped("gone", true), child, scoped("forked", true)]);
    world.sweep().await;
    let refs = git(
        &world.project,
        &["for-each-ref", "--format=%(refname)", "refs/vanish"],
    );
    assert!(!refs.contains("/gone/"), "{refs}");
    assert!(
        refs.contains("/live/") && refs.contains("/forked/"),
        "{refs}"
    );
    assert_eq!(*world.core.deleted_scopes.lock().unwrap(), ["scope-gone"]);
}

#[tokio::test]
async fn folders_no_thread_uses_are_only_reported() {
    let world = World::new();
    let unused = world.paths.worktrees_dir.join("project").join("unused");
    write(&unused.join("file"), "x");
    // Reported once it is an hour old; a new one may belong to a thread still being made.
    let report = world.sweep().await;
    assert!(!report.entries.iter().any(|e| e.thread_id.is_none()));
    assert!(unused.exists());
}
