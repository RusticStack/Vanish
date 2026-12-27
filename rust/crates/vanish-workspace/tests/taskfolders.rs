//! Task folders, folders the server makes itself and restored worktrees, with real repositories.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::HashMap;
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::*;
use vanish_contracts::{
    ProjectId, ProjectTrackedFolder, TaskFolder, ThreadId, WorktreeLayoutCommandKind as Kind,
};
use vanish_workspace::lease::Leases;
use vanish_workspace::managed::{CreateFailure, ManagedFolders, ProjectHost};
use vanish_workspace::restore::{RestoreError, RestoreThread, Restorer};
use vanish_workspace::taskfolders::{
    Claimed, Create, Failure, NewWorktree, Project, ProjectCommands, Remove, TaskFolders, TaskHost,
    Thread, Worktrees, command_hash, left_out_detail,
};
use vanish_workspace::types::Cancel;

fn run(cwd: &str, args: &[&str]) -> Result<String, Failure> {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .output()
        .map_err(|e| Failure::new(e.to_string()))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(Failure::new(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

struct TestGit {
    /// A repository whose worktrees cannot be made.
    refuses: Mutex<String>,
}

impl Worktrees for TestGit {
    fn has_commit(&self, cwd: &str, ref_name: &str) -> Result<bool, Failure> {
        Ok(run(
            cwd,
            &[
                "rev-parse",
                "--verify",
                "-q",
                &format!("{ref_name}^{{commit}}"),
            ],
        )
        .is_ok())
    }
    fn remote_exists(&self, cwd: &str, remote: &str) -> Result<bool, Failure> {
        Ok(run(cwd, &["remote", "get-url", remote]).is_ok())
    }
    fn remote_branch_exists(&self, cwd: &str, remote: &str, branch: &str) -> Result<bool, Failure> {
        self.has_commit(cwd, &format!("refs/remotes/{remote}/{branch}"))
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
        let out = run(cwd, &["branch", "--format=%(refname:short)"])?;
        Ok(out.lines().map(str::to_owned).collect())
    }
    fn create_worktree(
        &self,
        request: &NewWorktree<'_>,
        _: &Cancel,
        progress: &mut dyn FnMut(Claimed),
    ) -> Result<(), Failure> {
        if *self.refuses.lock().unwrap() == request.repository {
            return Err(Failure::new("refused"));
        }
        let mut args = vec!["worktree", "add"];
        if let Some(branch) = request.new_ref_name {
            args.extend(["-b", branch]);
        }
        args.extend([request.path, request.ref_name]);
        run(request.repository, &args)?;
        progress(Claimed::Worktree);
        if exists(&at(request.repository, "locked.env")) {
            let detail = "Could not copy locked.env: it is a link.";
            progress(Claimed::NotCopied(detail.to_owned()));
        }
        Ok(())
    }
    fn remove_worktree(&self, cwd: &str, path: &str, force: bool, _: bool) -> Result<(), Failure> {
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(path);
        run(cwd, &args).map(drop)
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

#[derive(Default)]
struct State {
    projects: Vec<Project>,
    threads: HashMap<ThreadId, Thread>,
    folders: Vec<(TaskFolder, String)>,
    worktrees: String,
    approvals: HashMap<Kind, String>,
    layout_runs: Vec<String>,
    commit_error: Option<String>,
}

#[derive(Default)]
struct Host(Mutex<State>);

impl TaskHost for Host {
    fn project(&self, id: &ProjectId) -> Result<Option<Project>, String> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .projects
            .iter()
            .find(|p| p.id == *id)
            .cloned())
    }
    fn projects(&self) -> Result<Vec<Project>, String> {
        Ok(self.0.lock().unwrap().projects.clone())
    }
    fn thread(&self, id: &ThreadId) -> Result<Option<Thread>, String> {
        Ok(self.0.lock().unwrap().threads.get(id).cloned())
    }
    fn thread_worktrees(&self) -> Result<Vec<(ThreadId, String)>, String> {
        let state = self.0.lock().unwrap();
        Ok(state
            .threads
            .iter()
            .filter_map(|(id, t)| Some((id.clone(), t.worktree_path.clone()?)))
            .collect())
    }
    fn find_task_folder(&self, candidates: &[String]) -> Result<Option<TaskFolder>, String> {
        let state = self.0.lock().unwrap();
        Ok(state
            .folders
            .iter()
            .filter(|(f, real)| candidates.contains(&f.root) || candidates.contains(real))
            .max_by_key(|(f, _)| f.root.len())
            .map(|(f, _)| f.clone()))
    }
    fn put_task_folder(&self, folder: &TaskFolder, real_root: &str) -> Result<(), String> {
        let mut state = self.0.lock().unwrap();
        state.folders.retain(|(f, _)| f.root != folder.root);
        state.folders.push((folder.clone(), real_root.to_owned()));
        Ok(())
    }
    fn remove_task_folder(&self, root: &str) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .folders
            .retain(|(f, _)| f.root != root);
        Ok(())
    }
    fn worktrees_directory(&self) -> Option<String> {
        Some(self.0.lock().unwrap().worktrees.clone())
    }
    fn managed_worktree_directories(&self) -> Vec<String> {
        vec![self.0.lock().unwrap().worktrees.clone()]
    }
    fn start_from_origin(&self, _: &ProjectId) -> Result<bool, String> {
        Ok(false)
    }
    fn approved_command_hash(&self, _: &ProjectId, kind: Kind) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().approvals.get(&kind).cloned())
    }
    fn run_layout_command(
        &self,
        folder: &str,
        command: &str,
        env: &[(&'static str, String)],
        _: &Cancel,
    ) -> Result<(), String> {
        self.0.lock().unwrap().layout_runs.push(command.to_owned());
        let env: HashMap<_, _> = env.iter().cloned().collect();
        if command.starts_with("make") {
            let path = &env["VANISH_WORKTREE_PROJECT_PATH"];
            let branch = &env["VANISH_WORKTREE_BRANCH"];
            run(folder, &["worktree", "add", "-b", branch, path, "main"]).map_err(|f| f.detail)?;
        }
        if command.ends_with("fail") {
            return Err("exit 1".to_owned());
        }
        Ok(())
    }
}

impl ProjectHost for Host {
    fn project_at(&self, root: &str) -> Result<Option<ProjectId>, String> {
        let state = self.0.lock().unwrap();
        Ok(state
            .projects
            .iter()
            .find(|p| p.workspace_root == root)
            .map(|p| p.id.clone()))
    }
    fn workspace_root(&self, project: &ProjectId) -> Result<Option<String>, String> {
        Ok(TaskHost::project(self, project)?.map(|p| p.workspace_root))
    }
    fn scratch_project(&self, root: &str) -> Result<ProjectId, String> {
        let id = ProjectId::new("scratch").unwrap();
        let mut state = self.0.lock().unwrap();
        state.projects.push(Project {
            id: id.clone(),
            title: "No project".to_owned(),
            workspace_root: root.to_owned(),
            tracked_folders: Vec::new(),
        });
        Ok(id)
    }
    fn create_project(&self, _: &str, _: &str) -> Result<ProjectId, CreateFailure> {
        Ok(ProjectId::new("named").unwrap())
    }
    fn initial_commit(&self, folder: &str) -> Result<(), String> {
        if let Some(error) = self.0.lock().unwrap().commit_error.clone() {
            return Err(error);
        }
        run(folder, &["commit", "-m", "Initial commit"])
            .map(drop)
            .map_err(|f| f.detail)
    }
}

struct Fixture {
    temp: Temp,
    git: Arc<TestGit>,
    host: Arc<Host>,
    tasks: Arc<TaskFolders>,
    leases: Leases,
}

fn repository(root: &str, relative: &str) -> String {
    let folder = mkdir(root, relative);
    run_git(&folder, &["init"]);
    put(&folder, "README.md", relative);
    run_git(&folder, &["add", "."]);
    run_git(&folder, &["commit", "-m", "initial"]);
    folder
}

/// A repository `shop` with a sibling repository `lib` tracked beside it.
fn fixture() -> (Fixture, String, String) {
    let temp = temp();
    let shop = repository(&temp.path, "code/shop");
    let lib = repository(&temp.path, "code/lib");
    let git = Arc::new(TestGit {
        refuses: Mutex::default(),
    });
    let host = Arc::new(Host::default());
    {
        let mut state = host.0.lock().unwrap();
        state.worktrees = mkdir(&temp.path, "worktrees");
        state.projects.push(Project {
            id: ProjectId::new("p").unwrap(),
            title: "Shop".to_owned(),
            workspace_root: shop.clone(),
            tracked_folders: vec![ProjectTrackedFolder {
                path: lib.clone(),
                name: "lib".to_owned(),
                discovered: None,
            }],
        });
    }
    let leases = Leases::default();
    let tasks = Arc::new(TaskFolders::new(
        git.clone(),
        host.clone(),
        leases.clone(),
        temp.path.clone(),
    ));
    let fixture = Fixture {
        temp,
        git,
        host,
        tasks,
        leases,
    };
    (fixture, shop, lib)
}

fn permitted() -> ProjectCommands {
    ProjectCommands::Permitted
}

fn create(
    fixture: &Fixture,
    branch: &str,
) -> Result<vanish_workspace::taskfolders::Created, vanish_workspace::taskfolders::TaskError> {
    let plan = fixture
        .tasks
        .plan(&ProjectId::new("p").unwrap(), None, false, false)?
        .unwrap();
    fixture.tasks.create(&Create {
        plan: &plan,
        branch,
        project_start: ("main", "main"),
        base_branch: None,
        start_from_origin: false,
        commands: &permitted,
        on_claimed: &|_, _| {},
        on_repository: &|_, _, _| {},
        cancel: &Cancel::default(),
    })
}

fn forget<'a>(force: bool) -> Remove<'a> {
    Remove {
        force,
        forget: true,
        commands: &permitted,
        delete_branch: None,
        delete_branch_in: None,
        inspect: None,
    }
}

fn head(cwd: &str) -> String {
    run_git(cwd, &["symbolic-ref", "--short", "HEAD"])
}

fn exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}

#[test]
fn a_project_and_its_sibling_stand_side_by_side_on_one_free_branch() {
    let (fixture, _, lib) = fixture();
    run_git(&lib, &["branch", "feature"]);
    let created = create(&fixture, "feature").unwrap();
    let folder = created.task_folder;
    assert_eq!(created.branch, "feature-2");
    assert_eq!(folder.project_path, at(&folder.root, "shop"));
    assert_eq!(
        folder.repositories[0].worktree_path,
        at(&folder.root, "lib")
    );
    assert_eq!(head(&folder.project_path), "feature-2");
    assert_eq!(head(&at(&folder.root, "lib")), "feature-2");
    let inside = at(&folder.root, "lib/src/deeper");
    assert_eq!(fixture.tasks.find(&inside).unwrap(), Some(folder.clone()));

    let renamed = fixture
        .tasks
        .rename_branch(&folder.root, "feature-2", "better")
        .unwrap();
    assert_eq!(renamed, "better");
    assert_eq!(head(&at(&folder.root, "lib")), "better");

    // Work in one repository keeps it and whatever must stay around it.
    put(&at(&folder.root, "lib"), "draft.txt", "mine");
    let removal = fixture.tasks.remove(&folder.root, &forget(false)).unwrap();
    assert_eq!(removal.removed, std::slice::from_ref(&folder.project_path));
    assert_eq!(removal.kept[0].0, at(&folder.root, "lib"));
    let removal = fixture.tasks.remove(&folder.root, &forget(true)).unwrap();
    assert!(removal.kept.is_empty(), "{:?}", removal.kept);
    assert!(!exists(&folder.root));
    assert_eq!(fixture.tasks.find(&folder.root).unwrap(), None);
}

#[test]
fn a_task_folder_tells_all_it_holds() {
    let (fixture, shop, _) = fixture();
    let folder = create(&fixture, "feature").unwrap().task_folder;
    let lib = at(&folder.root, "lib");
    let contents = fixture.tasks.contents(&folder.project_path).unwrap();
    let both = [
        ("shop".to_owned(), folder.project_path.clone()),
        ("lib".to_owned(), lib.clone()),
    ];
    assert_eq!(contents.checkouts, both);
    // What lies in a checkout is Git's to tell.
    put(&lib, "draft.txt", "mine");
    assert_eq!(
        fixture.tasks.contents(&folder.root).unwrap().own_files,
        Ok(false)
    );
    mkdir(&folder.root, "notes");
    put(&at(&folder.root, "notes"), "plan.md", "mine");
    assert_eq!(
        fixture.tasks.contents(&folder.root).unwrap().own_files,
        Ok(true)
    );
    // One repository of it goes alone, and so does a worktree that is no task folder.
    let one = fixture.tasks.contents(&lib).unwrap();
    assert_eq!(one.checkouts, [("lib".to_owned(), lib)]);
    let plain = fixture.tasks.contents(&shop).unwrap();
    assert_eq!(plain.checkouts, [("shop".to_owned(), shop)]);
}

#[test]
fn a_task_folder_names_the_ignored_files_it_lacks() {
    let (fixture, _, lib) = fixture();
    put(&lib, "locked.env", "KEY=1");
    let created = create(&fixture, "feature").unwrap();
    assert_eq!(
        left_out_detail(&created).as_deref(),
        Some("lib: Could not copy locked.env: it is a link.")
    );
}

#[test]
fn a_failed_repository_removes_what_was_created() {
    let (fixture, shop, lib) = fixture();
    *fixture.git.refuses.lock().unwrap() = lib.clone();
    let error = create(&fixture, "feature").unwrap_err();
    assert!(
        error
            .detail
            .starts_with("Could not create the lib worktree"),
        "{error}"
    );
    assert_eq!(run_git(&shop, &["branch", "--list", "feature"]), "");
    assert_eq!(run_git(&shop, &["worktree", "list"]).lines().count(), 1);
    assert!(fixture.host.0.lock().unwrap().folders.is_empty());
}

#[test]
fn a_worktree_in_use_is_not_removed_and_a_repository_can_be_added_later() {
    let (fixture, shop, _) = fixture();
    let extra = repository(&fixture.temp.path, "code/extra");
    let created = create(&fixture, "feature").unwrap();
    let folder = created.task_folder;
    let thread = ThreadId::new("t").unwrap();
    fixture.host.0.lock().unwrap().threads.insert(
        thread.clone(),
        Thread {
            project_id: ProjectId::new("p").unwrap(),
            worktree_path: Some(folder.project_path.clone()),
            branch: Some("feature".to_owned()),
        },
    );
    let refused = fixture.tasks.add_repository(&thread, &extra, None);
    assert!(refused.unwrap_err().detail.contains("not a tracked folder"));
    fixture.host.0.lock().unwrap().projects[0]
        .tracked_folders
        .push(ProjectTrackedFolder {
            path: extra.clone(),
            name: "extra".to_owned(),
            discovered: None,
        });
    let updated = fixture.tasks.add_repository(&thread, &extra, None).unwrap();
    assert_eq!(updated.repositories.len(), 2);
    assert_eq!(head(&at(&folder.root, "extra")), "feature");

    let error = fixture
        .tasks
        .remove_worktree(&shop, &folder.root, true, &permitted)
        .unwrap_err();
    assert_eq!(error.detail, "The worktree is still used by a thread.");
    assert!(exists(&folder.project_path));
    fixture.host.0.lock().unwrap().threads.clear();
    fixture
        .tasks
        .remove_worktree(&shop, &folder.root, true, &permitted)
        .unwrap();
    assert!(!exists(&folder.root));
}

#[test]
fn a_layout_command_runs_only_once_its_exact_text_is_approved() {
    let (fixture, shop, _) = fixture();
    put(
        &shop,
        "vanish.json",
        r#"{"worktreeLayout":{"create":"make","remove":"tear down"}}"#,
    );
    let id = ProjectId::new("p").unwrap();
    let error = create(&fixture, "feature").unwrap_err();
    assert!(error.detail.contains("nobody has approved"), "{error}");
    fixture
        .host
        .0
        .lock()
        .unwrap()
        .approvals
        .insert(Kind::Create, command_hash("make "));
    assert!(create(&fixture, "feature").is_err());
    assert!(fixture.host.0.lock().unwrap().layout_runs.is_empty());

    for (kind, text) in [(Kind::Create, "make"), (Kind::Remove, "tear down")] {
        let mut state = fixture.host.0.lock().unwrap();
        state.approvals.insert(kind, command_hash(text));
    }
    assert!(
        fixture
            .tasks
            .layout_commands(&id)
            .unwrap()
            .iter()
            .all(|c| c.approved)
    );
    let created = create(&fixture, "feature").unwrap();
    assert!(created.laid_out_by_project);
    assert!(created.task_folder.project_is_worktree);
    fixture
        .tasks
        .remove(&created.task_folder.root, &forget(false))
        .unwrap();
    assert_eq!(
        fixture.host.0.lock().unwrap().layout_runs,
        ["make", "tear down"]
    );

    // What a failed command checked out goes with it.
    put(
        &shop,
        "vanish.json",
        r#"{"worktreeLayout":{"create":"make then fail"}}"#,
    );
    fixture
        .host
        .0
        .lock()
        .unwrap()
        .approvals
        .insert(Kind::Create, command_hash("make then fail"));
    let error = create(&fixture, "other").unwrap_err();
    assert!(error.detail.contains("layout command failed"), "{error}");
    assert_eq!(run_git(&shop, &["branch", "--list", "other"]), "");
    assert_eq!(run_git(&shop, &["worktree", "list"]).lines().count(), 1);
}

#[test]
fn a_missing_worktree_is_checked_out_again() {
    let (fixture, shop, _) = fixture();
    let state_dir = mkdir(&fixture.temp.path, "state");
    let scratch = at(&fixture.temp.path, "scratch");
    let restorer = Restorer::new(
        fixture.git.clone(),
        fixture.host.clone(),
        fixture.tasks.clone(),
        fixture.leases.clone(),
        scratch,
        &state_dir,
    );
    let worktrees = fixture.host.0.lock().unwrap().worktrees.clone();
    let path = at(&worktrees, "shop/topic");
    let mut thread = RestoreThread {
        project_id: ProjectId::new("p").unwrap(),
        worktree_path: Some(path.clone()),
        branch: Some("topic".to_owned()),
        commands: ProjectCommands::Permitted,
    };
    // Leftovers of a removed checkout are cleared; a user's file is not.
    put(&path, "node_modules/x.js", "");
    assert_eq!(restorer.find_removed(&thread), Some(path.clone()));
    restorer.restore(&thread).unwrap();
    assert_eq!(head(&path), "topic");
    assert!(!exists(&at(&path, "node_modules")));
    let running = restorer.begin_setup(&path, false).unwrap();
    assert!(restorer.begin_setup(&path, false).is_none());
    drop(running);
    restorer.setup_done(&path).unwrap();
    assert!(restorer.begin_setup(&path, false).is_none());
    assert_eq!(restorer.find_removed(&thread), None);

    // Outside the managed folders, and by a path with `..`, nothing is made.
    for outside in [
        at(&fixture.temp.path, "elsewhere/shop/topic"),
        at(&worktrees, "shop/../shop/again"),
        at(&worktrees, "too/deep/again"),
    ] {
        thread.worktree_path = Some(outside.clone());
        restorer.restore(&thread).unwrap();
        assert!(!exists(&outside), "{outside}");
    }

    let empty = mkdir(&fixture.temp.path, "empty");
    run_git(&empty, &["init"]);
    fixture.host.0.lock().unwrap().projects[0].workspace_root = empty;
    thread.worktree_path = Some(at(&worktrees, "empty/new"));
    let error = restorer.restore(&thread).unwrap_err();
    assert!(matches!(error, RestoreError::NoBase { .. }), "{error}");
    drop(shop);
}

#[test]
fn new_projects_and_scratch_folders() {
    let temp = temp();
    let host = Arc::new(Host::default());
    let folders = ManagedFolders::new(git(), host.clone(), temp.path.clone());
    let first = folders.create_named_project("My Shop").unwrap();
    assert_eq!(first.workspace_root, at(&temp.path, "projects/my-shop"));
    assert_eq!(first.commit_error, None);
    assert_eq!(
        run_git(&first.workspace_root, &["ls-files"]),
        "README.md\nassets/icon.svg"
    );
    host.0.lock().unwrap().commit_error = Some("Author identity unknown".to_owned());
    let second = folders.create_named_project("My Shop").unwrap();
    assert_eq!(second.workspace_root, at(&temp.path, "projects/my-shop-2"));
    assert!(second.commit_error.unwrap().starts_with("Git has no name"));

    let scratch = folders.ensure_scratch_project().unwrap();
    assert!(folders.is_scratch_project(&scratch));
    let thread = ThreadId::new("thread:ABCDEF-123456789").unwrap();
    let made = folders
        .folder_for_thread(&scratch, &thread, "Fix the café menu, please, today")
        .unwrap()
        .unwrap();
    assert!(
        made.ends_with("fix-the-cafe-menu-please-23456789"),
        "{made}"
    );
    let again = folders
        .folder_for_thread(&scratch, &thread, "Fix the café menu, please, today")
        .unwrap()
        .unwrap();
    assert!(again.ends_with("please-threadabcdef123456789"), "{again}");
    let other = ProjectId::new("other").unwrap();
    assert_eq!(
        folders.folder_for_thread(&other, &thread, "x").unwrap(),
        None
    );

    let inside = repository(&temp.path, "checkout");
    let folders = ManagedFolders::new(git(), host, mkdir(&inside, "home"));
    assert_eq!(folders.scratch_root(), None);
    let error = folders.ensure_scratch_project().unwrap_err();
    assert!(
        error.to_string().contains("inside the Git repository"),
        "{error}"
    );
}
