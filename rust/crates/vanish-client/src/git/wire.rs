//! What the server sends, as the plain types beside this file.

use std::collections::HashMap;

use vanish_contracts as contracts;
use vanish_contracts::{
    GitActionProgressEvent as Event, GitRunStackedActionResultBranchStatus as BranchStatus,
    GitRunStackedActionResultPushStatus as PushStatus, VcsStatusStreamEvent, WorkspaceFolderState,
};

use super::branches::Ref;
use super::progress::{Done, Progress, done};
use super::repositories::{Member, OwnFolder, Touched, Tracked};
use super::status::{Against, ChangedFile, Local, Remote, StatusEvent};
use super::worktree::{Used, below, name};
use crate::chat::ChatData;
use crate::shell::{ProjectShell, ThreadShell};

#[must_use]
pub fn status_event(event: VcsStatusStreamEvent) -> StatusEvent {
    match event {
        VcsStatusStreamEvent::Snapshot(event) => {
            StatusEvent::All(local(event.local), event.remote.map(remote))
        }
        VcsStatusStreamEvent::LocalUpdated(event) => StatusEvent::Local(local(event.local)),
        VcsStatusStreamEvent::RemoteUpdated(event) => StatusEvent::Remote(event.remote.map(remote)),
    }
}

fn local(sent: contracts::VcsStatusLocalResult) -> Local {
    let tree = sent.working_tree;
    Local {
        repository: sent.is_repo,
        root: tree.root_path,
        origin: sent.has_primary_remote,
        is_default: sent.is_default_ref,
        branch: sent.ref_name,
        changed: sent.has_working_tree_changes,
        files: tree.files.into_iter().map(changed_file).collect(),
        insertions: tree.insertions,
        deletions: tree.deletions,
        against: sent.branch_changes.map(against),
    }
}

fn changed_file(file: contracts::VcsRefreshStatusResultWorkingTreeFilesItem) -> ChangedFile {
    ChangedFile {
        path: file.path,
        insertions: file.insertions,
        deletions: file.deletions,
    }
}

fn against(changes: contracts::VcsRefreshStatusResultBranchChanges) -> Against {
    Against {
        base: changes.base_ref,
        insertions: changes.insertions,
        deletions: changes.deletions,
    }
}

fn remote(sent: contracts::VcsStatusRemoteResult) -> Remote {
    Remote {
        upstream: sent.has_upstream,
        ahead: sent.ahead_count,
        behind: sent.behind_count,
        refs_revision: sent.refs_revision,
    }
}

/// Where the new chats of a project work while the user chooses nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceDefaults {
    /// None: no setting says it, so the file of the project may.
    pub mode: Option<contracts::ThreadEnvMode>,
    /// A new worktree starts from the branch as it is on the remote.
    pub from_origin: bool,
}

/// The settings of a project count before those of its server.
#[must_use]
pub fn workspace_defaults(
    config: &contracts::ServerConfig,
    project: &ProjectShell,
    has_chats: bool,
) -> WorkspaceDefaults {
    use contracts::ThreadEnvMode as Mode;
    let settings = &config.settings;
    let mut own = settings.project_settings_overrides.iter();
    let own = own
        .find(|(id, _)| id.as_str() == project.id.as_str())
        .map(|(_, own)| own);
    let of_project = own
        .and_then(|own| own.default_thread_env_mode)
        .or_else(|| project.default_thread_env_mode.flatten());
    // A project that Vanish just made has nothing to branch from before its first chat.
    let is_new = || {
        let root = config.new_projects_root.as_deref();
        let below = root.and_then(|root| below(root, &project.workspace_root));
        !has_chats && below.is_some_and(|name| !name.contains('/'))
    };
    let of_server = || match settings.default_thread_env_mode {
        Some(Mode::Worktree) if is_new() => Some(Mode::Local),
        mode => mode,
    };
    WorkspaceDefaults {
        mode: of_project.or_else(of_server),
        from_origin: own
            .and_then(|own| own.new_worktrees_start_from_origin)
            .unwrap_or(settings.new_worktrees_start_from_origin),
    }
}

/// Whether the server deletes a worktree of the project by itself once its last chat is deleted.
#[must_use]
pub fn cleans_up(settings: &contracts::ServerSettingsFullWire, project: &str) -> bool {
    use contracts::ServerSettingsFullWireWorktreeCleanup as Cleanup;
    let mut own = settings.project_settings_overrides.iter();
    let own = own
        .find(|(id, _)| id.as_str() == project)
        .and_then(|(_, own)| own.worktree_cleanup.as_ref());
    match own.unwrap_or(&settings.worktree_cleanup) {
        Some(Cleanup::Custom(custom)) => custom.rules.worktree_on_delete,
        Some(Cleanup::Off(_)) => false,
        None => settings.storage_cleanup.worktree_on_delete,
    }
}

/// The files of a single look at a folder.
#[must_use]
pub fn files(sent: contracts::VcsRefreshStatusResult) -> Vec<ChangedFile> {
    let files = sent.working_tree.files.into_iter();
    files.map(changed_file).collect()
}

#[must_use]
pub fn branch(sent: contracts::VcsRef) -> Ref {
    Ref {
        remote: sent.is_remote == Some(true),
        name: sent.name,
        remote_name: sent.remote_name,
        current: sent.current,
        is_default: sent.is_default,
        worktree: sent.worktree_path,
    }
}

/// What a message of a running action means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Nothing to show.
    Begun,
    Goes(Progress),
    /// `branch` is the one it made.
    Done {
        done: Done,
        branch: Option<String>,
        pushed: bool,
    },
    Failed {
        text: String,
        branch: Option<String>,
    },
}

#[must_use]
pub fn step(event: Event) -> Step {
    match event {
        Event::ActionStarted(_) => Step::Begun,
        Event::PhaseStarted(event) => Step::Goes(Progress::Phase { label: event.label }),
        Event::HookStarted(event) => Step::Goes(Progress::HookStarted {
            name: event.hook_name,
        }),
        Event::HookOutput(event) => Step::Goes(Progress::HookOutput { text: event.text }),
        Event::HookFinished(_) => Step::Goes(Progress::HookFinished),
        Event::ActionFinished(event) => {
            let (branch, toast) = (event.result.branch, event.result.toast);
            Step::Done {
                done: done(&toast.title, toast.description.as_deref()),
                pushed: event.result.push.status == PushStatus::Pushed,
                branch: branch
                    .name
                    .filter(|_| branch.status == BranchStatus::Created),
            }
        }
        Event::ActionFailed(event) => Step::Failed {
            text: event.message,
            branch: event.created_branch,
        },
    }
}

#[must_use]
pub fn tracked(folder: contracts::WorkspaceFolder) -> Tracked {
    Tracked {
        name: folder.name,
        path: folder.path,
        git: folder.state == WorkspaceFolderState::Git,
        empty: folder.has_commits == Some(false),
    }
}

#[must_use]
pub fn own_folder(folder: contracts::TaskFolder) -> OwnFolder {
    let member = |item: contracts::TaskFolderRepository| Member {
        name: item.name,
        path: item.repository_path,
        worktree: item.worktree_path,
    };
    OwnFolder {
        root: folder.root,
        project_root: folder.project_root,
        project: folder.project_is_worktree,
        members: folder.repositories.into_iter().map(member).collect(),
    }
}

/// What goes for good with a worktree, a line for each. An answer that did not come says so too.
#[must_use]
pub fn losses(
    folder: &str,
    answer: Result<contracts::WorkspaceWorktreeLossesResult, String>,
) -> Vec<String> {
    match answer {
        Ok(answer) => answer
            .losses
            .into_iter()
            .map(|loss| format!("{}: {}", loss.name, loss.reason))
            .collect(),
        Err(error) => vec![format!("{folder}: could not be checked ({error})")],
    }
}

/// The repositories a chat changed, the last changed first; one no turn has a checkpoint for yet
/// comes last, by name.
#[must_use]
pub fn touched(chat: &ChatData) -> Vec<Touched> {
    let mut last: HashMap<&str, u64> = HashMap::new();
    for checkpoint in chat.checkpoints.values() {
        if checkpoint.run_id.is_some() {
            let at = last.entry(checkpoint.scope_id.as_str()).or_default();
            *at = (*at).max(checkpoint.ordinal_within_scope + 1);
        }
    }
    let mut found: Vec<_> = chat
        .checkpoint_scopes
        .values()
        .filter_map(|scope| {
            let path = scope.repository_path.clone()?;
            let label = scope.label.clone();
            let item = Touched {
                name: label.unwrap_or_else(|| name(&scope.cwd).to_owned()),
                path,
                folder: scope.cwd.clone(),
            };
            Some((last.get(scope.id.as_str()).copied().unwrap_or(0), item))
        })
        .collect();
    found.sort_by(|(a_at, a), (b_at, b)| {
        b_at.cmp(a_at)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    found.into_iter().map(|(_, item)| item).collect()
}

/// What the list of chats says about the folders in use.
#[must_use]
pub fn used(thread: &ThreadShell) -> Used<'_> {
    Used {
        thread: thread.id.as_str(),
        project: Some(thread.project_id.as_str()),
        branch: thread.branch.as_deref(),
        worktree: thread.worktree_path.as_deref(),
        updated_at: thread.updated_at.epoch_millis(),
        archived: thread.archived_at.is_some(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::progress::Progress;
    use super::super::status::Status;
    use super::*;
    use serde_json::json;

    fn local_part(branch: Option<&str>) -> serde_json::Value {
        json!({
            "isRepo": true,
            "hasPrimaryRemote": true,
            "isDefaultRef": false,
            "refName": branch,
            "hasWorkingTreeChanges": true,
            "workingTree": {
                "rootPath": "C:/work/api",
                "files": [{ "path": "src/a.rs", "insertions": 4, "deletions": 1 }],
                "insertions": 4,
                "deletions": 1
            },
            "branchChanges": { "baseRef": "main", "insertions": 9, "deletions": 2 }
        })
    }

    #[test]
    fn a_status_is_put_together_from_the_messages_of_its_stream() {
        let snapshot =
            json!({ "_tag": "snapshot", "local": local_part(Some("fix")), "remote": null });
        let state = Status::after(
            None,
            status_event(serde_json::from_value(snapshot).unwrap()),
        );
        assert_eq!(state.local.branch.as_deref(), Some("fix"));
        assert_eq!(state.local.root.as_deref(), Some("C:/work/api"));
        assert_eq!(state.local.files[0].insertions, 4);
        assert_eq!(
            state.local.against.as_ref().unwrap().base.as_deref(),
            Some("main")
        );
        let far = json!({
            "_tag": "remoteUpdated",
            "remote": { "hasUpstream": true, "aheadCount": 2, "behindCount": 0, "pr": null, "refsRevision": 7 }
        });
        let state = Status::after(
            Some(state),
            status_event(serde_json::from_value(far).unwrap()),
        );
        assert_eq!(
            (state.remote.ahead, state.remote.refs_revision),
            (2, Some(7))
        );
        assert!(state.local.changed);
    }

    #[test]
    fn a_worktree_that_nobody_could_check_is_not_called_empty() {
        let found =
            json!({ "losses": [{ "name": "ui", "reason": "has uncommitted changes (2 files)" }] });
        let found = serde_json::from_value(found).unwrap();
        assert_eq!(
            losses("fix", Ok(found)),
            ["ui: has uncommitted changes (2 files)"]
        );
        let none = serde_json::from_value(json!({ "losses": [] })).unwrap();
        assert!(losses("fix", Ok(none)).is_empty());
        assert_eq!(
            losses("fix", Err("Not connected.".to_owned())),
            ["fix: could not be checked (Not connected.)"]
        );
    }

    #[test]
    fn a_finished_action_names_the_branch_only_when_it_made_one() {
        let event = |status: &str| {
            json!({
                "actionId": "a", "cwd": "C:/work/api", "action": "commit", "kind": "action_finished",
                "result": {
                    "action": "commit",
                    "branch": { "status": status, "name": "feature/limits" },
                    "commit": { "status": "created", "commitSha": "3f9c2ab", "subject": "Add limits" },
                    "push": { "status": "skipped_not_requested" },
                    "pr": { "status": "skipped_not_requested" },
                    "toast": { "title": "Committed 3f9c2ab", "description": "Add limits", "cta": { "kind": "none" } }
                }
            })
        };
        for (status, made) in [
            ("created", Some("feature/limits")),
            ("skipped_not_requested", None),
        ] {
            let Step::Done {
                done,
                branch,
                pushed,
            } = step(serde_json::from_value(event(status)).unwrap())
            else {
                panic!("not done");
            };
            assert_eq!(done.title, "Committed 3f9c2ab");
            assert_eq!(branch.as_deref(), made);
            assert!(!pushed);
        }
        for (status, expected) in [("pushed", true), ("skipped_up_to_date", false)] {
            let mut answer = event("skipped_not_requested");
            answer["result"]["push"]["status"] = json!(status);
            let Step::Done { pushed, .. } = step(serde_json::from_value(answer).unwrap()) else {
                panic!("not done");
            };
            assert_eq!(pushed, expected);
        }
    }

    #[test]
    fn the_steps_of_an_action_carry_their_words() {
        let phase = json!({
            "actionId": "a", "cwd": "C:/work/api", "action": "commit_push", "kind": "phase_started",
            "phase": "push", "label": "Pushing..."
        });
        let expected = Step::Goes(Progress::Phase {
            label: "Pushing...".into(),
        });
        assert_eq!(step(serde_json::from_value(phase).unwrap()), expected);
    }

    #[test]
    fn a_project_can_decide_for_itself_whether_its_worktrees_are_deleted() {
        let settings = |value: serde_json::Value| serde_json::from_value(value).unwrap();
        let rules = json!({
            "worktreeAfterDays": null, "worktreeOnMerge": false, "worktreeOnDelete": true, "worktreeUnchanged": false
        });
        assert!(!cleans_up(&settings(json!({})), "api"));
        let all = settings(json!({
            "storageCleanup": { "worktreeOnDelete": true },
            "projectSettingsOverrides": { "web": { "worktreeCleanup": { "mode": "off" } } }
        }));
        assert!(cleans_up(&all, "api") && !cleans_up(&all, "web"));
        let one = settings(json!({
            "worktreeCleanup": { "mode": "off" },
            "projectSettingsOverrides": { "web": { "worktreeCleanup": { "mode": "custom", "rules": rules } } }
        }));
        assert!(!cleans_up(&one, "api") && cleans_up(&one, "web"));
    }
}
