//! What storage cleanup asks of the rest of the server.
//!
//! Where an answer is not known, the one that keeps the files is given.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::de::DeserializeOwned;
use tokio::sync::broadcast::error::RecvError;
use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2AppThreadForkedFrom as ForkedFrom,
    OrchestrationV2AppThreadLineageRelationshipToParent as Relation,
    OrchestrationV2AppThreadSettledOverride as Settled, OrchestrationV2CheckpointScope,
    OrchestrationV2ProviderFailureClass as FailureClass, OrchestrationV2ProviderSession,
    OrchestrationV2ShellThreadStatus as ShellStatus, OrchestrationV2ThreadShell, ServerSettings,
    ThreadId,
};
use vanish_core::effects::checkpoint_refs_of;
use vanish_core::model::{DomainEvent, Error, EventExt as _, SettingsSource as _};
use vanish_core::react::held_for_limit_reset;
use vanish_core::sessions::Sessions;
use vanish_core::settling::Settling;
use vanish_core::store::reads;
use vanish_db::rusqlite::{self, Connection};
use vanish_git::status::ChangeRequestLookup;
use vanish_github::model::State;
use vanish_github::{pull, repo};
use vanish_settings::cleanup::{
    CheckpointScope, Host, HostError, HostResult, PendingDeletion, Project, PullRequest,
    PullRequestQuery, Snapshot, Terminal, Thread,
};
use vanish_terminal::TerminalManager;
use vanish_terminal::types::Status as TerminalStatus;
use vanish_workflows::tasks::ScheduledTasks;
use vanish_workspace::lease::{Lease, Leases};
use vanish_workspace::paths;

use super::records::{Records, now};
use super::source::GitHost;
use super::task_folders;
use crate::rpc::blocking;
use crate::server::Server;

/// Has the folder of a deleted chat removed as soon as its agent let go of it, not at the next
/// hourly sweep.
pub(crate) async fn follow_deletions(server: Arc<Server>) {
    let mut commits = server.records.store.subscribe();
    loop {
        let commit = match commits.recv().await {
            Ok(commit) => commit,
            Err(RecvError::Lagged(_)) => {
                server.cleanup.thread_deleted();
                continue;
            }
            Err(RecvError::Closed) => return,
        };
        for stored in &commit.events {
            match &stored.event {
                DomainEvent::ProviderSessionAttached(update)
                    if matches!(update.payload.status.as_str(), "stopped" | "error") =>
                {
                    server
                        .cleanup
                        .session_stopped(Path::new(&update.payload.cwd));
                }
                event if event.event_type() == "thread.deleted" => {
                    let (thread_id, after) = (event.event_thread_id().clone(), Arc::clone(&server));
                    server.spawn(async move {
                        let store = &after.records.store;
                        if let Err(error) = store.thread_effects_settled(&thread_id).await {
                            tracing::warn!(%thread_id, %error, "could not wait for the end of a deleted chat");
                        }
                        after.cleanup.thread_deleted();
                    });
                }
                _ => {}
            }
        }
    }
}

pub(crate) struct CleanupHost {
    pub(crate) records: Records,
    pub(crate) sessions: Arc<Sessions>,
    pub(crate) source: Arc<GitHost>,
    pub(crate) terminals: TerminalManager,
    pub(crate) scheduled: ScheduledTasks,
    pub(crate) settling: Settling,
    pub(crate) leases: Leases,
}

fn failed(error: impl std::fmt::Display) -> HostError {
    HostError(error.to_string())
}

fn stored<T: DeserializeOwned>(body: &str) -> Result<T, Error> {
    serde_json::from_str(body)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)).into())
}

fn text<'a>(row: &'a rusqlite::Row<'_>, at: usize) -> Result<&'a str, rusqlite::Error> {
    Ok(row.get_ref(at)?.as_str()?)
}

fn at_rest(status: ShellStatus) -> bool {
    matches!(
        status,
        ShellStatus::Idle
            | ShellStatus::Completed
            | ShellStatus::Interrupted
            | ShellStatus::Failed
            | ShellStatus::Cancelled
            | ShellStatus::RolledBack
    )
}

/// What the stored rows say of every thread.
struct Rows {
    projects: Vec<Project>,
    threads: Vec<Thread>,
    /// Sessions not ended, with their folders. Whether a process is alive is asked elsewhere.
    sessions: Vec<OrchestrationV2ProviderSession>,
}

fn unfinished_effects(conn: &Connection) -> Result<HashMap<String, bool>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT thread_id, MAX(status <> 'failed') FROM outbox
         WHERE status NOT IN ('succeeded', 'cancelled') GROUP BY thread_id",
    )?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn scopes_of_deleted(conn: &Connection) -> Result<HashMap<String, Vec<CheckpointScope>>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT records.body FROM records JOIN threads ON threads.id = records.thread_id
         WHERE records.kind = 'scope' AND threads.deleted_at IS NOT NULL",
    )?;
    let mut rows = statement.query([])?;
    let mut found: HashMap<String, Vec<CheckpointScope>> = HashMap::new();
    while let Some(row) = rows.next()? {
        let scope: OrchestrationV2CheckpointScope = stored(text(row, 0)?)?;
        found
            .entry(scope.thread_id.to_string())
            .or_default()
            .push(CheckpointScope {
                ref_prefix: checkpoint_refs_of(&scope.id),
                id: scope.id.to_string(),
                cwd: Some(PathBuf::from(scope.cwd)),
                repository_scoped: scope.repository_path.is_some(),
            });
    }
    Ok(found)
}

fn thread(
    thread: OrchestrationV2AppThread,
    shell: Option<OrchestrationV2ThreadShell>,
    unfinished: Option<bool>,
    checkpoint_scopes: Vec<CheckpointScope>,
) -> Thread {
    let deleted = thread.deleted_at.is_some();
    let shell = shell.as_ref();
    let activity = [
        shell.and_then(|shell| shell.latest_user_message_at),
        shell.and_then(|shell| shell.latest_run_requested_at.flatten()),
        shell.and_then(|shell| shell.latest_run_started_at.flatten()),
        shell.and_then(|shell| shell.latest_run_completed_at.flatten()),
    ];
    let created_at = thread.created_at.epoch_millis();
    Thread {
        id: thread.id.to_string(),
        project_id: thread.project_id.to_string(),
        title: thread.title,
        branch: thread.branch,
        worktree_path: thread.worktree_path.map(PathBuf::from),
        // A live thread without its row is not known to rest.
        at_rest: shell.map_or(deleted, |shell| at_rest(shell.status)),
        active_run: shell.is_some_and(|shell| shell.active_run_id.is_some()),
        background_tasks: shell.is_some_and(|shell| !shell.pending_background_tasks.is_empty()),
        pending_request: shell.is_some_and(|shell| shell.pending_runtime_request.is_some()),
        queued_turn: !deleted && unfinished == Some(true),
        held_for_limit_reset: false,
        activity_at: activity
            .into_iter()
            .flatten()
            .map(|at| at.epoch_millis())
            .fold(created_at, i64::max),
        updated_at: thread.updated_at.epoch_millis(),
        settled_at: thread.settled_at.map(|at| at.epoch_millis()),
        kept_active: thread.settled_override == Some(Settled::Active),
        pinned: thread.pinned_at.flatten().is_some(),
        archived: thread.archived_at.is_some(),
        parent: thread.lineage.parent_thread_id.map(|id| id.to_string()),
        root: thread.lineage.root_thread_id.to_string(),
        subagent: thread.lineage.relationship_to_parent == Some(Relation::Subagent),
        side_chat: thread.lineage.side_chat == Some(true),
        forked_from: match thread.forked_from {
            Some(ForkedFrom::Run(run)) => Some(run.thread_id.to_string()),
            _ => None,
        },
        deleted,
        pending_deletion: match unfinished {
            _ if !deleted => PendingDeletion::None,
            None => PendingDeletion::None,
            Some(true) => PendingDeletion::Running,
            Some(false) => PendingDeletion::Failed,
        },
        settle_script_queued: false,
        scheduled_task: false,
        checkpoint_scopes,
    }
}

/// Whether the thread may wait for a usage limit: the full answer reads its runs.
fn limited(thread: &OrchestrationV2AppThread, shell: Option<&OrchestrationV2ThreadShell>) -> bool {
    shell.is_some_and(|shell| {
        shell.status == ShellStatus::Failed
            && shell.last_error_class == Some(Some(FailureClass::UsageLimit))
    }) && thread.archived_at.is_none()
        && thread.deleted_at.is_none()
}

fn rows(conn: &Connection, settings: &ServerSettings) -> Result<Rows, Error> {
    let unfinished = unfinished_effects(conn)?;
    let mut scopes = scopes_of_deleted(conn)?;
    let mut statement = conn.prepare_cached(
        "SELECT threads.id, threads.body, shell.body FROM threads
         LEFT JOIN shell ON shell.thread_id = threads.id",
    )?;
    let mut found = statement.query([])?;
    let mut threads = Vec::new();
    let mut limited_ids = Vec::new();
    while let Some(row) = found.next()? {
        let id = text(row, 0)?;
        let shell: Option<OrchestrationV2ThreadShell> = match row
            .get_ref(2)?
            .as_str_or_null()
            .map_err(rusqlite::Error::from)?
        {
            Some(body) => Some(stored(body)?),
            None => None,
        };
        let app_thread: OrchestrationV2AppThread = stored(text(row, 1)?)?;
        if limited(&app_thread, shell.as_ref()) {
            limited_ids.push(app_thread.id.clone());
        }
        threads.push(thread(
            app_thread,
            shell,
            unfinished.get(id).copied(),
            scopes.remove(id).unwrap_or_default(),
        ));
    }
    for id in held_for_limit_reset(conn, &limited_ids, settings, now())? {
        if let Some(thread) = threads.iter_mut().find(|thread| thread.id == id.as_str()) {
            thread.held_for_limit_reset = true;
        }
    }
    let mut statement =
        conn.prepare_cached("SELECT body FROM provider_sessions WHERE status <> 'stopped'")?;
    let bodies = statement.query_map([], |row| row.get::<_, String>(0))?;
    let sessions = bodies
        .map(|body| stored(&body?))
        .collect::<Result<_, Error>>()?;
    let projects = reads::projects(conn)?.into_iter().map(|project| Project {
        id: project.project_id.to_string(),
        workspace_root: PathBuf::from(project.workspace_root),
        deleted: project.deleted_at.is_some(),
    });
    Ok(Rows {
        projects: projects.collect(),
        threads,
        sessions,
    })
}

impl CleanupHost {
    async fn look(&self) -> HostResult<Snapshot> {
        let Rows {
            projects,
            mut threads,
            sessions,
        } = self
            .records
            .store
            .read({
                let settings = self.records.settings.settings();
                move |conn| rows(conn, &settings)
            })
            .await
            .map_err(failed)?;
        let tasks = self.scheduled.list().await.map_err(failed)?.tasks;
        let scheduled: HashSet<String> = tasks
            .iter()
            .filter(|task| task.enabled)
            .filter_map(|task| task.thread_id.as_ref().map(ToString::to_string))
            .collect();
        for thread in &mut threads {
            thread.scheduled_task = scheduled.contains(&thread.id);
            thread.settle_script_queued =
                ThreadId::new(thread.id.clone()).is_ok_and(|id| self.settling.script_waits(&id));
        }
        let task_folders = task_folders::all(&self.records).await.map_err(failed)?;
        Ok(Snapshot {
            projects,
            threads,
            live_session_dirs: sessions
                .into_iter()
                .filter(|session| self.sessions.is_live(&session.id))
                .map(|session| PathBuf::from(session.cwd))
                .collect(),
            terminals: self
                .terminals
                .list_metadata()
                .into_iter()
                .filter(|terminal| {
                    matches!(
                        terminal.status,
                        TerminalStatus::Starting | TerminalStatus::Running
                    )
                })
                .map(|terminal| Terminal {
                    cwd: PathBuf::from(terminal.cwd),
                    worktree_path: terminal.worktree_path.map(PathBuf::from),
                })
                .collect(),
            task_folders: task_folders
                .into_iter()
                .map(|folder| PathBuf::from(folder.root))
                .collect(),
        })
    }
}

/// A branch can have an identically named pull request on a mirror. Recheck
/// the repository after the provider replied, including the instance path.
fn cleanup_pull(
    repository: &repo::Locator,
    branch: &str,
    pull: pull::PullRequest,
) -> Option<PullRequest> {
    if repository.host.is_empty()
        || repository.owner.is_empty()
        || repository.name.is_empty()
        || repo::host_key(&pull.host) != repo::host_key(&repository.host)
        || !pull
            .repository
            .eq_ignore_ascii_case(&repository.name_with_owner())
        || pull.number == 0
        || pull.is_cross_repository
        || branch.is_empty()
        || pull.head_branch != branch
        || pull.base_branch.is_empty()
    {
        return None;
    }
    Some(PullRequest {
        merged: pull.state == State::Merged,
        head_ref: pull.head_branch,
        base_ref: pull.base_branch,
        head_sha: pull.head_sha,
    })
}

impl Host for CleanupHost {
    type Guard = Lease;

    async fn snapshot(&self) -> HostResult<Snapshot> {
        self.look().await
    }

    /// Threads need no hold of their own: what a removal changes for them is their folder, and a
    /// command that starts work there waits for its lease.
    async fn hold(&self, folder: &Path) -> HostResult<Lease> {
        let (leases, path) = (self.leases.clone(), paths::text(folder));
        Ok(blocking(move || leases.workspace(&path)).await)
    }

    async fn pull_request(&self, query: &PullRequestQuery) -> HostResult<Option<PullRequest>> {
        let lookup = ChangeRequestLookup {
            branch: &query.branch,
            upstream_ref: None,
            default_branch: None,
            is_default_branch: false,
            refresh_missing: query.manual,
        };
        let Some(pull) = self
            .source
            .verified_branch_pull_request(&query.cwd, &lookup)
            .await
        else {
            return Ok(None);
        };
        let Some(repository) = self.source.repository(&query.cwd).await else {
            return Ok(None);
        };
        Ok(cleanup_pull(&repository, &query.branch, pull))
    }

    async fn worktree_changed(&self, path: &Path) {
        self.source.changed(path).await;
    }

    async fn delete_checkpoint_scopes(&self, ids: &[String]) -> HostResult<()> {
        let ids = ids.to_vec();
        let removal = self.records.store.transact(move |tx| {
            let mut checkpoints = tx.conn().prepare_cached(
                "DELETE FROM records WHERE kind = 'checkpoint'
                   AND json_extract(body, '$.scopeId') = ?1
                   AND thread_id IN (SELECT id FROM threads WHERE deleted_at IS NOT NULL)",
            )?;
            let mut scopes = tx.conn().prepare_cached(
                "DELETE FROM records WHERE kind = 'scope' AND id = ?1
                   AND thread_id IN (SELECT id FROM threads WHERE deleted_at IS NOT NULL)",
            )?;
            for id in &ids {
                checkpoints.execute([id])?;
                scopes.execute([id])?;
            }
            Ok::<_, Error>(())
        });
        removal.await.map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merge_must_belong_to_this_branch_on_the_primary_instance() {
        let mut repository = repo::Locator {
            host: "https://forge.example:3000/Team".into(),
            owner: "Owner".into(),
            name: "Repo".into(),
        };
        let merged = |host: &str| pull::PullRequest {
            host: host.into(),
            repository: "owner/repo".into(),
            number: 12,
            state: State::Merged,
            head_branch: "feature".into(),
            base_branch: "main".into(),
            ..Default::default()
        };
        let pull = merged(&repository.host);
        assert!(cleanup_pull(&repository, "feature", pull.clone()).is_some_and(|p| p.merged));
        assert!(cleanup_pull(&repository, "other", pull).is_none());
        for host in [
            "github.com",
            "https://forge.example:3000/team",
            "https://forge.example:3001/Team",
        ] {
            assert!(cleanup_pull(&repository, "feature", merged(host)).is_none());
        }
        repository.host = "github.com".into();
        let pull = merged("GitHub.com");
        assert!(cleanup_pull(&repository, "feature", pull.clone()).is_some_and(|p| p.merged));
        repository.owner = "another".into();
        assert!(cleanup_pull(&repository, "feature", pull).is_none());
    }
}
