//! What Git is told to do, from the button to the last step.

use std::future::poll_fn;
use std::pin::pin;
use std::rc::Rc;
use std::task::Poll;

use nsh_core::prelude::*;
use serde_json::json;
use tokio::sync::Notify;
use vanish_client::contracts::{
    GitActionProgressEvent, GitHomeInput, GitLfsEndpoint, GitRunStackedActionInput,
    GitStackedAction, ProjectId, ThreadId, VcsCreateRefInput, VcsInitInput, VcsPullInput,
    VcsPullResultStatus, VcsRemoveWorktreeInput, VcsSwitchRefInput,
    WorkspaceAddTaskFolderRepositoryInput, WorkspaceApproveLayoutCommandsInput,
    WorkspaceApproveLayoutCommandsInputApprovalsItem, WorkspaceLayoutCommandsInput,
    WorkspaceTaskFolderInput, WorktreeLayoutCommand, WorktreeLayoutCommandKind, methods,
};
use vanish_client::git::actions::ActionKind;
use vanish_client::git::branches::{confirmed, local_name, new_name};
use vanish_client::git::progress::{Running, pulled, said};
use vanish_client::git::status::Remote;
use vanish_client::git::wire::{self, Step};
use vanish_client::git::worktree::name as folder_name;
use vanish_client::{Feed, FeedEvent, ServerKey, new_id};

use super::ask::{self, ask};
use super::folders::{self, Folder, now};
use super::world::{self, At};
use super::{
    GitActionKind, GitPlace, GitRun, LeftWorktree, PickedBranch, WorktreeCommand,
    WorktreeCommandKind, branches, invented, queries, views,
};
use crate::live;

/// The steps of a running action.
enum Steps {
    Live(Feed<GitActionProgressEvent>),
    Invented(invented::Run),
}

impl Steps {
    async fn next(&mut self) -> Result<Step, String> {
        match self {
            Self::Live(feed) => loop {
                match feed.next().await {
                    Some(FeedEvent::Value(event)) => return Ok(wire::step(event)),
                    Some(FeedEvent::Restarted) => {}
                    Some(FeedEvent::Failed(error)) => return Err(error.to_string()),
                    None => return Err("The action ended without a result.".to_owned()),
                }
            },
            Self::Invented(run) => Ok(run.next().await),
        }
    }

    /// The next step, or None when the user cancelled.
    async fn next_unless(&mut self, cancel: &Notify) -> Option<Result<Step, String>> {
        let mut next = pin!(self.next());
        let mut cancelled = pin!(cancel.notified());
        poll_fn(|context| {
            if cancelled.as_mut().poll(context).is_ready() {
                return Poll::Ready(None);
            }
            next.as_mut().poll(context).map(Some)
        })
        .await
    }
}

fn text(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Marks a folder as busy with an action. Two at once would work on one index.
fn start(folder: &Folder, kind: ActionKind) -> Result<Rc<Notify>, String> {
    let cancel = Rc::new(Notify::new());
    let held = cancel.clone();
    folders::update(folder, |state| {
        if state.running.is_some() {
            return Err("Another Git action runs in this folder.".to_owned());
        }
        state.running = Some(Running::new(kind, now()));
        state.cancel = Some(held);
        state.done = None;
        Ok(cancel)
    })
}

fn stop(folder: &Folder) {
    folders::update(folder, |state| {
        state.running = None;
        state.cancel = None;
    });
}

/// One proposed push. Only the display address leaves Rust. Closing the dialog drops the
/// confirmation and continuing consumes it, even when the command fails.
#[class]
pub struct GitPush(Option<Reviewed>);

struct Reviewed {
    place: GitPlace,
    run: GitRun,
    at: At,
    branch: Option<String>,
    endpoint: Option<GitLfsEndpoint>,
}

pub async fn review_push(place: GitPlace, run: GitRun) -> Result<GitPush, String> {
    if !matches!(run.action, GitActionKind::Push | GitActionKind::CommitPush) {
        return Err("This action does not push.".to_owned());
    }
    let at = At::of(&place);
    let folder = at.found()?;
    let branch = folders::with(&folder, |state| state.branch().map(str::to_owned));
    let endpoint = if super::homes::supported(&folder.server) {
        let input = GitHomeInput { cwd: folder.path };
        ask::<methods::GitReviewPush>(&folder.server, input)
            .await?
            .filter(|endpoint| endpoint.confirmation.is_some())
    } else {
        None
    };
    Ok(GitPush(Some(Reviewed {
        place,
        run,
        at,
        branch,
        endpoint,
    })))
}

#[class]
impl GitPush {
    /// Where Git LFS would upload files, only when this push needs permission.
    pub fn address(&self) -> Option<String> {
        Some(self.0.as_ref()?.endpoint.as_ref()?.address.clone())
    }

    /// Start the exact action just reviewed. A refusal never reaches the commit step.
    pub async fn proceed(this: Instance<Self>, approved: bool) -> Result<bool, String> {
        let Some(checked) = this.with_mut(|push| push.answer(approved))? else {
            return Ok(false);
        };
        folders::to_the_end(checked.execute()).await
    }

    fn answer(&mut self, approved: bool) -> Result<Option<Reviewed>, String> {
        let checked = self.0.take().ok_or("Review this push again.")?;
        Ok(approved.then_some(checked))
    }
}

impl Reviewed {
    async fn execute(self) -> Result<bool, String> {
        let current = At::of(&self.place);
        let folder = current.found()?;
        if self.at.folder != current.folder
            || self.at.project_id != current.project_id
            || self.at.thread != current.thread
            || self.at.worktree != current.worktree
            || !folders::with(&folder, |state| state.branch() == self.branch.as_deref())
        {
            return Err("The checkout changed. Review the push again.".to_owned());
        }
        let confirmation = self.endpoint.and_then(|endpoint| endpoint.confirmation);
        execute(current, self.run, confirmation).await
    }
}

/// A local action can start directly. Every action which pushes goes through GitPush.
pub async fn run(place: GitPlace, run: GitRun) -> Result<bool, String> {
    if matches!(run.action, GitActionKind::Push | GitActionKind::CommitPush) {
        return Err("Review the push before continuing.".to_owned());
    }
    execute(At::of(&place), run, None).await
}

async fn execute(at: At, run: GitRun, lfs_confirmation: Option<String>) -> Result<bool, String> {
    let kind = ActionKind::from(run.action);
    let action = match kind {
        ActionKind::Commit => GitStackedAction::Commit,
        ActionKind::Push => GitStackedAction::Push,
        ActionKind::CommitPush => GitStackedAction::CommitPush,
        ActionKind::Pull => return pull_at(at).await.map(|()| true),
        ActionKind::Sync => return Err("Rebase or merge the branch first.".to_owned()),
    };
    let folder = at.found()?;
    let message = run.message.as_deref().and_then(text);
    let (files, branch) = folders::with(&folder, |state| {
        let files = state.files.as_deref().filter(|_| run.chosen_files);
        let chosen = files.and_then(|files| state.selection.paths(files));
        (chosen, state.branch().map(str::to_owned))
    });
    let cancel = start(&folder, kind)?;
    let mut steps = match live::client() {
        Some(client) => {
            let input = GitRunStackedActionInput {
                lfs_confirmation,
                action_id: new_id().to_string(),
                cwd: folder.path.clone(),
                action,
                commit_message: message,
                feature_branch: run.new_branch.then_some(true),
                expected_branch: branch,
                file_paths: files,
                thread_id: at.thread.as_deref().and_then(|id| ThreadId::new(id).ok()),
                project_id: at
                    .project_id
                    .as_deref()
                    .and_then(|id| ProjectId::new(id).ok()),
            };
            let server = folder.server.clone();
            Steps::Live(client.perform::<methods::GitRunStackedAction>(server, &input))
        }
        None => {
            invented::note(
                "run",
                &json!({
                    "action": invented::action_name(run.action),
                    "message": message,
                    "newBranch": run.new_branch,
                    "files": files,
                    "branch": branch,
                    "lfsApproved": lfs_confirmation.is_some(),
                }),
            );
            Steps::Invented(invented::Run::new(
                &folder,
                kind,
                message,
                run.new_branch,
                files,
            ))
        }
    };
    let (result, made) = loop {
        match steps.next_unless(&cancel).await {
            None => break (Ok(false), None),
            Some(Err(error)) => break (Err(said(&error).to_owned()), None),
            Some(Ok(Step::Begun)) => {}
            Some(Ok(Step::Goes(progress))) => folders::update(&folder, |state| {
                if let Some(running) = &mut state.running {
                    running.apply(progress, now());
                }
            }),
            Some(Ok(Step::Done {
                done,
                branch,
                pushed,
            })) => {
                folders::quietly(&folder, |state| state.selection.clear());
                folders::finished(&folder, done);
                if pushed {
                    super::homes::after_push(&folder);
                }
                break (Ok(true), branch);
            }
            Some(Ok(Step::Failed { text, branch })) => {
                break (Err(said(&text).to_owned()), branch);
            }
        }
    };
    // Ends the stream, and with it a cancelled action.
    drop(steps);
    stop(&folder);
    if let Some(branch) = made {
        on_branch(&folder, &branch, false);
        // The commit is made. Only the note where the chat works can fail, and the card says
        // when the two differ.
        let _ = follow(&at, branch, at.worktree.clone()).await;
    }
    folders::refresh(&folder);
    result
}

/// What the folder's status will say in a moment.
fn on_branch(folder: &Folder, branch: &str, is_default: bool) {
    folders::update(folder, |state| {
        if let Some(status) = &mut state.status
            && status.local.branch.as_deref() != Some(branch)
        {
            status.local.branch = Some(branch.to_owned());
            status.local.is_default = is_default;
            status.local.against = None;
            status.remote = Remote {
                refs_revision: status.remote.refs_revision,
                ..Remote::default()
            };
        }
    });
}

/// Notes the branch and the folder with the chat. A new chat keeps them itself.
async fn follow(at: &At, branch: String, worktree: Option<String>) -> Result<(), String> {
    match &at.thread {
        Some(thread) if !at.beside => {
            world::move_chat(at.server.clone(), thread.clone(), Some(branch), worktree).await
        }
        _ => Ok(()),
    }
}

pub async fn pull(place: GitPlace) -> Result<(), String> {
    pull_at(At::of(&place)).await
}

async fn pull_at(at: At) -> Result<(), String> {
    let folder = at.found()?;
    invented::note("pull", &json!(folder.path));
    start(&folder, ActionKind::Pull)?;
    invented::pause("Pulling").await;
    let input = VcsPullInput {
        cwd: folder.path.clone(),
    };
    let answer = ask::<methods::VcsPull>(&folder.server, input).await;
    let result = answer.map(|answer| {
        let changed = answer.status == VcsPullResultStatus::Pulled;
        let done = pulled(changed, &answer.ref_name, answer.upstream_ref.as_deref());
        folders::finished(&folder, done);
    });
    stop(&folder);
    folders::refresh(&folder);
    result
}

pub fn cancel(place: &GitPlace) {
    if let Some(folder) = At::of(place).folder {
        let cancel = folders::with(&folder, |state| state.cancel.clone());
        if let Some(cancel) = cancel {
            cancel.notify_one();
        }
    }
}

pub async fn init(place: GitPlace) -> Result<(), String> {
    let folder = At::of(&place).found()?;
    invented::note("init", &json!(folder.path));
    folders::update(&folder, |state| state.initializing = true);
    invented::pause("Initializing").await;
    let input = VcsInitInput {
        cwd: folder.path.clone(),
        kind: None,
    };
    let answer = ask::<methods::VcsInit>(&folder.server, input).await;
    folders::update(&folder, |state| state.initializing = false);
    folders::refresh(&folder);
    answer
}

/// A branch on its way into a folder.
struct Checkout {
    at: At,
    /// Whose controls show it.
    shown: Folder,
    /// Where it gets checked out.
    there: Folder,
    /// The worktree the chat works in afterwards.
    worktree: Option<String>,
    branch: String,
    is_default: bool,
}

impl Checkout {
    /// Shows the branch at once, runs `command`, which gives the name the branch has now, and
    /// notes it with the chat. The old one is back when it fails.
    async fn run(
        self,
        command: impl Future<Output = Result<Option<String>, String>>,
    ) -> Result<PickedBranch, String> {
        let branch = self.branch.clone();
        folders::update(&self.shown, |state| state.switching = Some(branch));
        invented::pause("Switching").await;
        let answer = command.await;
        let result = match answer {
            Ok(name) => {
                let branch = name.unwrap_or(self.branch);
                on_branch(&self.there, &branch, self.is_default);
                let moved = follow(&self.at, branch, self.worktree.clone()).await;
                moved.map(|()| PickedBranch {
                    worktree_path: self.worktree,
                })
            }
            Err(error) => Err(error),
        };
        folders::update(&self.shown, |state| state.switching = None);
        folders::refresh(&self.there);
        result
    }
}

async fn switch(folder: Folder, name: String) -> Result<Option<String>, String> {
    let input = VcsSwitchRefInput {
        cwd: folder.path,
        ref_name: name,
    };
    let answer = ask::<methods::VcsSwitchRef>(&folder.server, input).await?;
    Ok(answer.ref_name)
}

pub async fn pick(place: GitPlace, name: String) -> Result<PickedBranch, String> {
    let shown = At::of(&place).found()?;
    invented::note("pickBranch", &json!({ "name": name, "folder": shown.path }));
    let listed = match branches::listed(&shown, &name) {
        Some(listed) => listed,
        None => queries::branch(&shown, &name)
            .await?
            .ok_or_else(|| format!("There is no branch {name} any more."))?,
    };
    let chosen = match listed.worktree.clone() {
        Some(path) => {
            let there = Folder {
                server: shown.server.clone(),
                path,
            };
            let fresh = queries::checked_out(&there, &name).await;
            confirmed(listed, fresh.as_deref())
        }
        None => listed,
    };
    // Read after the question: the chat may have begun to run meanwhile.
    let at = At::of(&place);
    let target = branches::target(&at, &chosen);
    if !target.stays && at.chat.as_ref().is_some_and(|chat| chat.running) {
        return Err("Stop the current turn to switch worktrees.".to_owned());
    }
    let branch = if chosen.remote {
        local_name(&chosen.name, chosen.remote_name.as_deref()).to_owned()
    } else {
        chosen.name.clone()
    };
    if target.reuses && !target.stays {
        follow(&at, branch, target.worktree.clone()).await?;
        return Ok(PickedBranch {
            worktree_path: target.worktree,
        });
    }
    let there = Folder {
        server: shown.server.clone(),
        path: target.folder,
    };
    let command = switch(there.clone(), chosen.name);
    let checkout = Checkout {
        at,
        shown,
        there,
        worktree: target.worktree,
        branch,
        is_default: chosen.is_default && !chosen.remote,
    };
    checkout.run(command).await
}

pub async fn create(place: GitPlace, name: String) -> Result<PickedBranch, String> {
    let at = At::of(&place);
    let folder = at.found()?;
    let name = new_name(&name);
    invented::note(
        "createBranch",
        &json!({ "name": name, "folder": folder.path }),
    );
    let input = VcsCreateRefInput {
        cwd: folder.path.clone(),
        ref_name: name.clone(),
        switch_ref: Some(true),
    };
    let server = folder.server.clone();
    let checkout = Checkout {
        worktree: at.worktree.clone(),
        at,
        shown: folder.clone(),
        there: folder,
        branch: name,
        is_default: false,
    };
    let command = async move {
        let answer = ask::<methods::VcsCreateRef>(&server, input).await?;
        Ok(Some(answer.ref_name))
    };
    checkout.run(command).await
}

/// Puts the chat's folder back on the branch the chat last ran on.
pub async fn restore(place: GitPlace) -> Result<(), String> {
    let at = At::of(&place);
    let folder = at.found()?;
    let Some(branch) = at.chat.as_ref().and_then(|chat| chat.branch.clone()) else {
        return Ok(());
    };
    let command = switch(folder.clone(), branch.clone());
    let checkout = Checkout {
        worktree: at.worktree.clone(),
        at,
        shown: folder.clone(),
        there: folder,
        branch,
        is_default: false,
    };
    checkout.run(command).await.map(drop)
}

impl From<WorktreeLayoutCommand> for WorktreeCommand {
    fn from(sent: WorktreeLayoutCommand) -> Self {
        Self {
            kind: match sent.kind {
                WorktreeLayoutCommandKind::Create => WorktreeCommandKind::Create,
                WorktreeLayoutCommandKind::Remove => WorktreeCommandKind::Remove,
            },
            command: sent.command,
            approved: sent.approved,
        }
    }
}

fn project_id(id: String) -> Result<ProjectId, String> {
    ProjectId::new(id).map_err(|error| error.to_string())
}

pub async fn layout_commands(
    server: ServerKey,
    id: String,
) -> Result<Vec<WorktreeCommand>, String> {
    let input = WorkspaceLayoutCommandsInput {
        project_id: project_id(id)?,
    };
    let answer = ask::<methods::WorkspaceLayoutCommands>(&server, input).await?;
    Ok(answer.commands.into_iter().map(Into::into).collect())
}

pub async fn approve(
    server: ServerKey,
    id: String,
    commands: Vec<WorktreeCommand>,
) -> Result<(), String> {
    invented::note("approve", &json!(commands.len()));
    let approval = |item: WorktreeCommand| WorkspaceApproveLayoutCommandsInputApprovalsItem {
        kind: match item.kind {
            WorktreeCommandKind::Create => WorktreeLayoutCommandKind::Create,
            WorktreeCommandKind::Remove => WorktreeLayoutCommandKind::Remove,
        },
        command: Some(item.command),
    };
    let input = WorkspaceApproveLayoutCommandsInput {
        project_id: project_id(id)?,
        approvals: commands.into_iter().map(approval).collect(),
    };
    ask::<methods::WorkspaceApproveLayoutCommands>(&server, input).await?;
    Ok(())
}

pub async fn left_worktree(server: ServerKey, thread: String) -> Option<LeftWorktree> {
    let path = world::left(&server, &thread)?;
    Some(LeftWorktree {
        lost: worktree_losses(server, path.clone()).await,
        folder: folder_name(&path).to_owned(),
        path,
    })
}

pub async fn worktree_losses(server: ServerKey, path: String) -> Vec<String> {
    let folder = folder_name(&path).to_owned();
    let input = WorkspaceTaskFolderInput {
        worktree_path: path,
    };
    let answer = ask::<methods::WorkspaceWorktreeLosses>(&server, input).await;
    wire::losses(&folder, answer)
}

pub async fn remove_worktree(server: ServerKey, id: String, path: String) -> Result<(), String> {
    invented::note("removeWorktree", &json!(path));
    let project = world::project(&server, &id);
    let input = VcsRemoveWorktreeInput {
        cwd: project.ok_or("The project is gone.")?.folder,
        path,
        force: Some(true),
    };
    ask::<methods::VcsRemoveWorktree>(&server, input).await
}

/// Reads which files changed, for the summary by kind of file.
pub async fn read_files(place: GitPlace) {
    let Some(folder) = At::of(&place).folder else {
        return;
    };
    if folders::with(&folder, |state| state.present_files().is_some()) {
        return;
    }
    if let Ok(files) = ask::changed_files(&folder).await {
        folders::update(&folder, |state| state.files = Some(files));
    }
}

/// Makes a worktree of another repository in the chat's own folder.
pub async fn add_repository(at: At, repository: String) -> Result<(), String> {
    let (Some(folder), Some(thread)) = (at.folder, at.thread) else {
        return Ok(());
    };
    let input = WorkspaceAddTaskFolderRepositoryInput {
        thread_id: ThreadId::new(thread).map_err(|error| error.to_string())?,
        repository_path: repository,
    };
    let own = ask::<methods::WorkspaceAddTaskFolderRepository>(&at.server, input).await?;
    queries::set_own_folder(&folder, wire::own_folder(own));
    views::changed();
    Ok(())
}

impl From<GitActionKind> for ActionKind {
    fn from(kind: GitActionKind) -> Self {
        match kind {
            GitActionKind::Commit => Self::Commit,
            GitActionKind::CommitPush => Self::CommitPush,
            GitActionKind::Push => Self::Push,
            GitActionKind::Pull => Self::Pull,
            GitActionKind::Sync => Self::Sync,
        }
    }
}

impl From<ActionKind> for GitActionKind {
    fn from(kind: ActionKind) -> Self {
        match kind {
            ActionKind::Commit => Self::Commit,
            ActionKind::CommitPush => Self::CommitPush,
            ActionKind::Push => Self::Push,
            ActionKind::Pull => Self::Pull,
            ActionKind::Sync => Self::Sync,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposed() -> GitPush {
        let place = GitPlace {
            server: "local".into(),
            thread: None,
            project: None,
            worktree: None,
            folder: Some("example".into()),
        };
        GitPush(Some(Reviewed {
            at: At::of(&place),
            place,
            run: GitRun {
                action: GitActionKind::CommitPush,
                message: None,
                new_branch: true,
                chosen_files: false,
            },
            branch: Some("main".into()),
            endpoint: Some(GitLfsEndpoint {
                address: "https://uploads.example.test/lfs".into(),
                confirmation: Some("only-this-request".into()),
            }),
        }))
    }

    #[test]
    fn accepting_or_canceling_consumes_the_push() {
        let mut canceled = proposed();
        assert!(canceled.answer(false).unwrap().is_none());
        assert!(canceled.answer(true).is_err());
        let mut agreed = proposed();
        assert_eq!(
            agreed.address().as_deref(),
            Some("https://uploads.example.test/lfs")
        );
        let received = agreed.answer(true).unwrap().unwrap();
        assert_eq!(
            received.endpoint.unwrap().confirmation.as_deref(),
            Some("only-this-request")
        );
        assert!(agreed.address().is_none());
        assert!(agreed.answer(true).is_err());
    }
}
