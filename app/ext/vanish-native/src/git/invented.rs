//! Invented repositories, chats and projects, for tests and pictures. They answer the requests a
//! server would, so the rest of this module runs as it does in the app.

mod remotes;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

use nsh_core::prelude::*;
use serde_json::{Value, json};
use vanish_client::ServerKey;
use vanish_client::git::actions::ActionKind;
use vanish_client::git::branches::{Ref, local_name, paired};
use vanish_client::git::progress::{Progress, done};
use vanish_client::git::repositories::Touched;
use vanish_client::git::status::{Against, ChangedFile, Local, Remote, StatusEvent};
use vanish_client::git::wire::Step;
use vanish_client::git::worktree::{Used, name as folder_name, same};

use super::folders::{self, Folder};
use super::world::{Chat, Project};
use super::{
    GitActionKind, TrackedRepository, WorktreeCommand, WorktreeCommandKind, queries, views,
};
use crate::live;

/// A changed file of an invented repository.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SampleFile {
    pub path: String,
    pub insertions: u32,
    pub deletions: u32,
}

/// A branch of an invented repository.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SampleBranch {
    pub name: String,
    pub remote: bool,
    /// Where it is checked out.
    pub worktree: Option<String>,
}

/// An invented folder.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SampleRepository {
    pub server: String,
    pub folder: String,
    /// False: a folder without Git.
    pub repository: bool,
    /// Null: no branch is checked out.
    pub branch: Option<String>,
    pub default_branch: String,
    /// It has a remote.
    pub origin: bool,
    pub upstream: bool,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<SampleFile>,
    /// The branch it is compared with, and how it differs from it.
    pub compared_with: Option<String>,
    pub insertions: u32,
    pub deletions: u32,
    pub branches: Vec<SampleBranch>,
}

/// An invented chat, as far as Git cares.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SampleChat {
    pub server: String,
    pub thread: String,
    pub project: String,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub running: bool,
    pub ran: bool,
    /// Epoch milliseconds.
    pub updated_at: f64,
}

/// An invented project.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SampleProject {
    pub server: String,
    pub project: String,
    pub folder: String,
    pub repositories: Vec<TrackedRepository>,
    pub worktree_by_default: bool,
    pub from_origin_by_default: bool,
    /// It holds the chats without a project.
    pub scratch: Option<bool>,
    /// What it runs for its worktrees.
    pub commands: Vec<WorktreeCommand>,
}

/// Repositories, chats and projects take the place of those with the same name; what is left out
/// stays.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitSample {
    pub repositories: Option<Vec<SampleRepository>>,
    pub chats: Option<Vec<SampleChat>>,
    pub projects: Option<Vec<SampleProject>>,
    /// The mirror and large files shown for a checkout.
    pub homes: Option<String>,
    /// Ask before uploading large files to this address. An empty address clears it.
    pub upload: Option<String>,
    /// The next command fails with this.
    pub fail: Option<String>,
    /// Commands stop at this step until it is taken away with "".
    pub pause_at: Option<String>,
    /// What a hook wrote where they stop.
    pub pause_output: Option<String>,
    /// The status stays unread.
    pub unread: Option<bool>,
    /// The status cannot be read. "" takes it away.
    pub status_error: Option<String>,
    /// The server is not connected.
    pub away: Option<bool>,
}

#[derive(Default)]
struct Sample {
    repositories: Vec<SampleRepository>,
    chats: Vec<SampleChat>,
    projects: Vec<SampleProject>,
    homes: remotes::SampleHomes,
    upload: Option<String>,
    fail: Option<String>,
    pause_at: String,
    pause_output: Option<String>,
    unread: bool,
    status_error: Option<String>,
    away: bool,
    sent: Vec<Value>,
}

thread_local! {
    static SAMPLE: RefCell<Sample> = RefCell::new(Sample::default());
}

fn sample<T>(look: impl FnOnce(&mut Sample) -> T) -> T {
    SAMPLE.with(|sample| look(&mut sample.borrow_mut()))
}

fn put<T>(all: &mut Vec<T>, new: Option<Vec<T>>, same: impl Fn(&T, &T) -> bool) {
    for item in new.unwrap_or_default() {
        match all.iter_mut().find(|held| same(held, &item)) {
            Some(held) => *held = item,
            None => all.push(item),
        }
    }
}

/// Takes over a change of the invented data.
pub fn change(next: GitSample) {
    let changed = next.homes.is_some();
    sample(|all| {
        put(&mut all.repositories, next.repositories, |a, b| {
            a.server == b.server && a.folder == b.folder
        });
        put(&mut all.chats, next.chats, |a, b| {
            a.server == b.server && a.thread == b.thread
        });
        put(&mut all.projects, next.projects, |a, b| {
            a.server == b.server && a.project == b.project
        });
        if next.fail.is_some() {
            all.fail = next.fail;
        }
        if let Some(upload) = next.upload {
            all.upload = Some(upload).filter(|address| !address.is_empty());
        }
        if let Some(mode) = next.homes {
            all.homes = remotes::SampleHomes::new(mode);
        }
        if let Some(step) = next.pause_at {
            all.pause_at = step;
            all.pause_output = next.pause_output;
        }
        if let Some(error) = next.status_error {
            all.status_error = Some(error).filter(|error| !error.is_empty());
        }
        all.unread = next.unread.unwrap_or(all.unread);
        all.away = next.away.unwrap_or(all.away);
    });
    queries::forget();
    show();
    if changed {
        super::homes::sample_changed();
    }
}

/// The status can be read again.
pub fn readable() {
    sample(|all| all.status_error = None);
    show();
}

/// Puts the state of the repositories where a server's answers go.
fn show() {
    let (repositories, unread, error) = sample(|all| {
        let error = all.status_error.clone();
        (all.repositories.clone(), all.unread, error)
    });
    for repository in repositories {
        let folder = Folder {
            server: ServerKey::new(&repository.server),
            path: repository.folder.clone(),
        };
        folders::quietly(&folder, |state| {
            if unread || error.is_some() {
                state.status = None;
                state.files = None;
                state.error.clone_from(&error);
            } else {
                let (local, remote) = repository.status();
                state.read(StatusEvent::All(local, Some(remote)), true);
            }
        });
    }
    views::changed();
}

impl SampleRepository {
    fn sum(&self, lines: fn(&SampleFile) -> u32) -> u64 {
        self.files.iter().map(|file| u64::from(lines(file))).sum()
    }

    fn status(&self) -> (Local, Remote) {
        let file = |file: &SampleFile| ChangedFile {
            path: file.path.clone(),
            insertions: file.insertions.into(),
            deletions: file.deletions.into(),
        };
        let local = Local {
            repository: self.repository,
            root: self.repository.then(|| self.folder.clone()),
            origin: self.origin,
            is_default: self.branch.as_ref() == Some(&self.default_branch),
            branch: self.branch.clone(),
            changed: !self.files.is_empty(),
            files: self.files.iter().map(file).collect(),
            insertions: self.sum(|file| file.insertions),
            deletions: self.sum(|file| file.deletions),
            against: self.compared_with.clone().map(|base| Against {
                base: Some(base),
                insertions: self.insertions.into(),
                deletions: self.deletions.into(),
            }),
        };
        let remote = Remote {
            upstream: self.upstream,
            ahead: self.ahead.into(),
            behind: self.behind.into(),
            refs_revision: Some(1),
        };
        (local, remote)
    }

    /// The branches as a server lists them: the current one, the default one, the others.
    fn refs(&self) -> Vec<Ref> {
        let item = |branch: &SampleBranch| {
            let current = !branch.remote && self.branch.as_ref() == Some(&branch.name);
            let remote = branch.name.split_once('/').filter(|_| branch.remote);
            Ref {
                name: branch.name.clone(),
                remote: branch.remote,
                remote_name: remote.map(|(name, _)| name.to_owned()),
                current,
                is_default: !branch.remote && branch.name == self.default_branch,
                worktree: match &branch.worktree {
                    None if current => Some(self.folder.clone()),
                    worktree => worktree.clone(),
                },
            }
        };
        let mut refs = paired(self.branches.iter().map(item).collect());
        refs.sort_by_key(|item| (!item.current, !item.is_default, item.remote));
        refs
    }

    fn check_out(&mut self, name: &str) {
        if !self.branches.iter().any(|branch| branch.name == name) {
            self.branches.push(SampleBranch {
                name: name.to_owned(),
                remote: false,
                worktree: None,
            });
        }
        self.branch = Some(name.to_owned());
    }

    fn unpublished(&mut self) {
        self.upstream = false;
        self.ahead = 0;
        self.behind = 0;
    }
}

pub fn connected() -> bool {
    sample(|all| !all.away)
}

pub fn chat(server: &ServerKey, thread: &str) -> Option<Chat> {
    sample(|all| {
        let mut chats = all.chats.iter();
        let chat = chats.find(|chat| chat.server == server.as_str() && chat.thread == thread)?;
        Some(Chat {
            project: chat.project.clone(),
            worktree: chat.worktree.clone(),
            branch: chat.branch.clone(),
            running: chat.running,
            ran: chat.ran,
            agent: false,
        })
    })
}

pub fn project(server: &ServerKey, id: &str) -> Option<Project> {
    sample(|all| {
        let mut projects = all.projects.iter();
        let project = projects.find(|item| item.server == server.as_str() && item.project == id)?;
        Some(Project {
            folder: project.folder.clone(),
            worktree_by_default: project.worktree_by_default,
            asks_file: false,
            from_origin_by_default: project.from_origin_by_default,
            scratch: project.scratch == Some(true),
            tracked: String::new(),
        })
    })
}

pub fn project_folders(server: &ServerKey) -> Vec<String> {
    sample(|all| {
        let projects = all.projects.iter();
        let here = projects.filter(|project| project.server == server.as_str());
        here.map(|project| project.folder.clone()).collect()
    })
}

pub fn with_used<T>(server: &ServerKey, look: impl FnOnce(Vec<Used<'_>>) -> T) -> T {
    let chats = sample(|all| all.chats.clone());
    let used = chats.iter().filter(|chat| chat.server == server.as_str());
    #[allow(clippy::cast_possible_truncation)]
    let used = used.map(|chat| Used {
        thread: &chat.thread,
        project: Some(&chat.project),
        branch: chat.branch.as_deref(),
        worktree: chat.worktree.as_deref(),
        updated_at: chat.updated_at as i64,
        archived: false,
    });
    look(used.collect())
}

/// A chat changed the repositories of its project that have changes.
pub fn touched(server: &ServerKey, thread: &str) -> Vec<Touched> {
    let Some(chat) = chat(server, thread) else {
        return Vec::new();
    };
    sample(|all| {
        let project = all
            .projects
            .iter()
            .find(|item| item.project == chat.project);
        let changed = |item: &&TrackedRepository| {
            let mut repositories = all.repositories.iter();
            repositories.any(|held| held.folder == item.path && !held.files.is_empty())
        };
        let touched = |item: &TrackedRepository| Touched {
            name: item.name.clone(),
            path: item.path.clone(),
            folder: item.path.clone(),
        };
        let tracked = project.map_or(&[][..], |project| &project.repositories);
        tracked.iter().filter(changed).map(touched).collect()
    })
}

pub fn move_chat(
    server: &ServerKey,
    thread: &str,
    branch: Option<String>,
    worktree: Option<String>,
) {
    sample(|all| {
        let mut chats = all.chats.iter_mut();
        let chat = chats.find(|chat| chat.server == server.as_str() && chat.thread == thread);
        if let Some(chat) = chat {
            chat.branch = branch;
            chat.worktree = worktree;
        }
    });
    views::changed();
}

pub fn action_name(kind: GitActionKind) -> &'static str {
    match kind {
        GitActionKind::Commit => "commit",
        GitActionKind::CommitPush => "commitPush",
        GitActionKind::Push => "push",
        GitActionKind::Pull => "pull",
        GitActionKind::Sync => "sync",
    }
}

/// Remembers a command for the test that asks for it.
pub fn note(command: &str, value: &Value) {
    if live::client().is_none() {
        sample(|all| all.sent.push(json!({ "command": command, "value": value })));
    }
}

/// The commands since the last call, as JSON.
pub fn sent() -> String {
    Value::Array(sample(|all| std::mem::take(&mut all.sent))).to_string()
}

fn paused(step: &str) -> bool {
    sample(|all| !all.pause_at.is_empty() && step.starts_with(&all.pause_at))
}

/// Waits while a test stops commands at this step.
pub async fn pause(step: &str) {
    if live::client().is_some() {
        return;
    }
    timer(Duration::from_millis(1)).await;
    while paused(step) {
        timer(Duration::from_millis(5)).await;
    }
}

/// Waits while nothing can be read.
pub async fn readiness() {
    while sample(|all| all.unread) {
        timer(Duration::from_millis(5)).await;
    }
}

fn field<'a>(input: &'a Value, name: &str) -> &'a str {
    input.get(name).and_then(Value::as_str).unwrap_or_default()
}

/// What a server would answer. None: it is no request of Git.
pub fn answer(method: &str, input: &Value) -> Option<Result<Value, String>> {
    let changes = matches!(
        method,
        "vcs.init"
            | "vcs.pull"
            | "vcs.createRef"
            | "vcs.switchRef"
            | "vcs.removeWorktree"
            | "git.setHomes"
            | "git.rescueMirror"
            | "git.downloadLargeFiles"
            | "workspace.approveLayoutCommands"
    );
    if changes && let Some(error) = sample(|all| all.fail.take()) {
        return Some(Err(error));
    }
    let answer = match method {
        "git.readHomes"
        | "git.setHomes"
        | "git.compareMirror"
        | "git.rescueMirror"
        | "git.downloadLargeFiles" => remotes::answer(method, input),
        "git.reviewPush" => {
            let upload = sample(|all| all.upload.clone());
            on_repository(input, |_| {
                upload.map_or(Value::Null, |address| {
                json!({ "address": address, "confirmation": "invented-upload-permission" })
            })
            })
        }
        "vcs.listRefs" => on_repository(input, |repository| list(repository, input)),
        "vcs.refreshStatus" => on_repository(input, |repository| status(repository, input)),
        "vcs.pull" => on_repository(input, |repository| {
            repository.behind = 0;
            let branch = repository.branch.clone().unwrap_or_default();
            let upstream = format!("origin/{branch}");
            json!({ "status": "pulled", "refName": branch, "upstreamRef": upstream })
        }),
        "vcs.switchRef" => on_repository(input, |repository| {
            let name = field(input, "refName");
            let branch = repository
                .branches
                .iter()
                .find(|branch| branch.name == name);
            let name = match branch {
                Some(branch) if branch.remote => local_name(name, None),
                _ => name,
            };
            repository.check_out(name);
            json!({ "refName": name })
        }),
        "vcs.createRef" => on_repository(input, |repository| {
            let name = field(input, "refName");
            repository.check_out(name);
            repository.unpublished();
            json!({ "refName": name })
        }),
        "vcs.init" => on_repository(input, |repository| {
            repository.repository = true;
            repository.origin = false;
            repository.files.clear();
            repository.unpublished();
            let main = repository.default_branch.clone();
            repository.check_out(&main);
            Value::Null
        }),
        "vcs.removeWorktree" => Ok(Value::Null),
        "workspace.listFolders" => on_project(input, |project| {
            let folder = |item: &TrackedRepository| json!({ "name": item.name, "path": item.path, "state": "git", "hasCommits": true });
            let folders: Vec<Value> = project.repositories.iter().map(folder).collect();
            json!({ "folders": folders })
        }),
        "workspace.taskFolder" => Ok(json!({ "taskFolder": null })),
        "workspace.worktreeLosses" => {
            let at = json!({ "cwd": field(input, "worktreePath") });
            on_repository(&at, |repository| {
                let losses: Vec<Value> = match repository.files.len() {
                    0 => Vec::new(),
                    count => {
                        let files = if count == 1 { "file" } else { "files" };
                        let reason = format!("has uncommitted changes ({count} {files})");
                        vec![json!({ "name": folder_name(&repository.folder), "reason": reason })]
                    }
                };
                json!({ "losses": losses })
            })
        }
        "workspace.layoutCommands" => on_project(input, |project| commands(project)),
        "workspace.approveLayoutCommands" => on_project(input, |project| {
            for command in &mut project.commands {
                command.approved = true;
            }
            commands(project)
        }),
        _ => return None,
    };
    if changes {
        show();
    }
    Some(answer)
}

fn on_repository(
    input: &Value,
    work: impl FnOnce(&mut SampleRepository) -> Value,
) -> Result<Value, String> {
    let folder = field(input, "cwd");
    sample(|all| {
        if let Some(error) = &all.status_error {
            return Err(error.clone());
        }
        let mut repositories = all.repositories.iter_mut();
        let found = repositories.find(|repository| same(&repository.folder, folder));
        found
            .map(work)
            .ok_or_else(|| format!("There is no folder {folder}."))
    })
}

fn on_project(
    input: &Value,
    work: impl FnOnce(&mut SampleProject) -> Value,
) -> Result<Value, String> {
    let id = field(input, "projectId");
    sample(|all| {
        let project = all
            .projects
            .iter_mut()
            .find(|project| project.project == id);
        project
            .map(work)
            .ok_or_else(|| format!("There is no project {id}."))
    })
}

fn commands(project: &SampleProject) -> Value {
    let command = |item: &WorktreeCommand| {
        let kind = match item.kind {
            WorktreeCommandKind::Create => "create",
            WorktreeCommandKind::Remove => "remove",
        };
        json!({ "kind": kind, "command": item.command, "approved": item.approved })
    };
    json!({ "commands": project.commands.iter().map(command).collect::<Vec<_>>() })
}

fn list(repository: &SampleRepository, input: &Value) -> Value {
    let number = |name: &str| input.get(name).and_then(Value::as_u64);
    let query = field(input, "query").to_lowercase();
    let local = field(input, "refKind") == "local";
    let mut refs = repository.refs();
    refs.retain(|item| item.name.to_lowercase().contains(&query) && !(local && item.remote));
    let total = refs.len();
    let start = usize::try_from(number("cursor").unwrap_or(0)).unwrap_or(0);
    let limit = usize::try_from(number("limit").unwrap_or(100)).unwrap_or(100);
    let page = refs.into_iter().skip(start).take(limit).map(|item| {
        let mut row = json!({
            "name": item.name,
            "isRemote": item.remote,
            "current": item.current,
            "isDefault": item.is_default,
            "worktreePath": item.worktree,
        });
        if let Some(remote) = item.remote_name {
            row["remoteName"] = remote.into();
        }
        row
    });
    json!({
        "refs": page.collect::<Vec<_>>(),
        "isRepo": repository.repository,
        "hasPrimaryRemote": repository.origin,
        "nextCursor": (start + limit < total).then_some(start + limit),
        "totalCount": total,
    })
}

fn status(repository: &SampleRepository, input: &Value) -> Value {
    if input.get("omitResult") == Some(&Value::Bool(true)) {
        return json!({ "omitted": true });
    }
    let (local, remote) = repository.status();
    let file = |file: &ChangedFile| json!({ "path": file.path, "insertions": file.insertions, "deletions": file.deletions });
    json!({
        "isRepo": local.repository,
        "hasPrimaryRemote": local.origin,
        "isDefaultRef": local.is_default,
        "refName": local.branch,
        "hasWorkingTreeChanges": local.changed,
        "workingTree": {
            "files": local.files.iter().map(file).collect::<Vec<_>>(),
            "insertions": local.insertions,
            "deletions": local.deletions,
        },
        "hasUpstream": remote.upstream,
        "aheadCount": remote.ahead,
        "behindCount": remote.behind,
        "pr": null,
    })
}

/// An invented commit or push, step by step.
pub struct Run {
    folder: Folder,
    kind: ActionKind,
    message: Option<String>,
    new_branch: bool,
    /// None: all of them.
    files: Option<Vec<String>>,
    steps: VecDeque<Progress>,
    label: String,
    /// The step to stop at before the next one.
    at: String,
}

const COMMIT: &str = "3f9c2ab";
const WRITTEN: &str = "Limit how often one key may call the public routes";
const NEW_BRANCH: &str = "feature/update";

impl Run {
    pub fn new(
        folder: &Folder,
        kind: ActionKind,
        message: Option<String>,
        new_branch: bool,
        files: Option<Vec<String>>,
    ) -> Self {
        let mut run = Self {
            folder: folder.clone(),
            kind,
            message,
            new_branch,
            files,
            steps: VecDeque::new(),
            label: String::new(),
            at: String::new(),
        };
        let commits = run.commits();
        let said = [
            (new_branch, "Preparing feature branch..."),
            (
                commits && run.message.is_none(),
                "Generating commit message...",
            ),
            (commits, "Committing..."),
            (kind != ActionKind::Commit, "Pushing..."),
        ];
        let said = said.into_iter().filter(|(said, _)| *said);
        run.steps = said
            .map(|(_, label)| Progress::Phase {
                label: label.into(),
            })
            .collect();
        run
    }

    fn with<T>(&self, work: impl FnOnce(&mut SampleRepository) -> T) -> Option<T> {
        sample(|all| {
            let mut repositories = all.repositories.iter_mut();
            repositories
                .find(|held| held.folder == self.folder.path)
                .map(work)
        })
    }

    fn commits(&self) -> bool {
        let changed = self.with(|repository| !repository.files.is_empty());
        self.kind != ActionKind::Push && changed == Some(true)
    }

    pub async fn next(&mut self) -> Step {
        pause(&self.at).await;
        let Some(step) = self.steps.pop_front() else {
            return self.finish();
        };
        match &step {
            Progress::Phase { label } => {
                self.label.clone_from(label);
                let output = sample(|all| all.pause_output.clone()).filter(|_| paused(label));
                if let Some(text) = output {
                    self.steps.push_front(Progress::HookOutput { text });
                    self.steps.push_front(Progress::HookStarted {
                        name: "pre-commit".into(),
                    });
                    self.at.clear();
                } else {
                    self.at.clone_from(label);
                }
            }
            // The hook's words come at once; the wait follows them.
            Progress::HookOutput { .. } => self.at.clone_from(&self.label),
            _ => {}
        }
        Step::Goes(step)
    }

    fn finish(&self) -> Step {
        if let Some(text) = sample(|all| all.fail.take()) {
            return Step::Failed { text, branch: None };
        }
        let commits = self.commits();
        let pushes = self.kind != ActionKind::Commit;
        let branch = self.with(|repository| {
            if self.new_branch {
                repository.check_out(NEW_BRANCH);
                repository.unpublished();
            }
            if commits {
                let left = |file: &SampleFile| {
                    let files = self.files.as_ref();
                    files.is_some_and(|files| !files.contains(&file.path))
                };
                repository.files.retain(left);
                repository.ahead += 1;
            }
            if pushes {
                repository.ahead = 0;
                repository.upstream = true;
            }
            repository.branch.clone().unwrap_or_default()
        });
        show();
        let title = match (pushes, commits) {
            (true, true) => format!("Pushed {COMMIT} to origin/{}", branch.unwrap_or_default()),
            (true, false) => format!("Pushed to origin/{}", branch.unwrap_or_default()),
            _ => format!("Committed {COMMIT}"),
        };
        let message = self.message.as_deref().unwrap_or(WRITTEN);
        let subject = message.lines().next().filter(|_| commits);
        Step::Done {
            done: done(&title, subject),
            pushed: pushes,
            branch: self.new_branch.then(|| NEW_BRANCH.to_owned()),
        }
    }
}
