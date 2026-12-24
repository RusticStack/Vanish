//! Whether a file restore touches only the thread's own work
//! (`CheckpointRestoreSafety.ts`). Checkpoints restore whole checkouts, which can turn out to be
//! shared. Only a rewind that restores files reads any of this.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2AppThreadForkedFrom as ForkedFrom,
    OrchestrationV2Command as Client, OrchestrationV2ProviderThreadStatus as ProviderThreadStatus,
    OrchestrationV2Subagent, OrchestrationV2SubagentOrigin as Origin, OrchestrationV2ThreadShell,
    OrchestrationV2TurnItemStatus as ItemStatus, ThreadId,
};
use vanish_db::rusqlite::Connection;

use crate::decide::items::TurnItemExt;
use crate::decide::{View, thread_state};
use crate::model::{Command, Error};

/// Failed stays out: errored sessions can keep streaming into the worktree.
fn stopped(status: &ItemStatus) -> bool {
    matches!(
        status,
        ItemStatus::Completed | ItemStatus::Interrupted | ItemStatus::Cancelled
    )
}

/// Another thread, as far as its folders and its place in a subagent tree matter.
struct Other {
    id: ThreadId,
    project: vanish_contracts::ProjectId,
    worktree: Option<String>,
    parent: Option<ThreadId>,
    subagent: bool,
}

pub(super) fn shares_workspace(view: &View<'_>, command: &Command) -> Result<bool, Error> {
    let Command::Client(command) = command else {
        return Ok(false);
    };
    let Client::CheckpointRollback(command) = command.as_ref() else {
        return Ok(false);
    };
    if command.restore_files == Some(false) {
        return Ok(false);
    }
    let Some(thread) = view.thread(&command.thread_id)? else {
        return Ok(false);
    };
    let Some(scope) = view.record::<vanish_contracts::OrchestrationV2CheckpointScope>(
        "scope",
        command.scope_id.as_str(),
    )?
    else {
        return Ok(false);
    };
    Ok(!is_isolated(view, &thread, &scope.cwd)?)
}

/// The path with every part that exists resolved. Storage cleanup may have removed the worktree;
/// a rewind makes it again.
pub(super) fn resolve(target: &str) -> PathBuf {
    let absolute = std::path::absolute(target).unwrap_or_else(|_| PathBuf::from(target));
    let mut cursor: &Path = &absolute;
    let mut trailing: Vec<OsString> = Vec::new();
    let resolved = loop {
        if let Ok(resolved) = std::fs::canonicalize(cursor) {
            break resolved;
        }
        match (cursor.parent(), cursor.file_name()) {
            (Some(parent), Some(name)) => {
                trailing.push(name.to_owned());
                cursor = parent;
            }
            _ => break cursor.to_path_buf(),
        }
    };
    let joined = trailing
        .iter()
        .rev()
        .fold(resolved, |path, name| path.join(name));
    if cfg!(windows) {
        // NTFS names differ only in case for the same folder.
        PathBuf::from(joined.to_string_lossy().to_lowercase())
    } else {
        joined
    }
}

fn others(conn: &Connection) -> Result<Vec<Other>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT id, project_id, worktree, parent_id,
                json_extract(body, '$.lineage.relationshipToParent') = 'subagent'
         FROM threads WHERE deleted_at IS NULL
         ORDER BY archived_at IS NOT NULL, updated_at, id",
    )?;
    let mut rows = statement.query([])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let invalid = |cause: String| Error::StoredRecord {
            table: "threads",
            cause,
        };
        let id: String = row.get(0)?;
        let project: String = row.get(1)?;
        let parent: Option<String> = row.get(3)?;
        found.push(Other {
            id: ThreadId::new(id.as_str()).map_err(|error| invalid(error.to_string()))?,
            project: vanish_contracts::ProjectId::new(project.as_str())
                .map_err(|error| invalid(error.to_string()))?,
            worktree: row.get(2)?,
            parent: parent.and_then(|parent| ThreadId::new(parent.as_str()).ok()),
            subagent: row.get::<_, Option<bool>>(4)? == Some(true),
        });
    }
    Ok(found)
}

/// Folders by thread.
fn folders(conn: &Connection, sql: &str) -> Result<HashMap<String, Vec<String>>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query([])?;
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    while let Some(row) = rows.next()? {
        if let Some(cwd) = row.get::<_, Option<String>>(1)? {
            found.entry(row.get(0)?).or_default().push(cwd);
        }
    }
    Ok(found)
}

fn is_isolated(
    view: &View<'_>,
    thread: &OrchestrationV2AppThread,
    scope_cwd: &str,
) -> Result<bool, Error> {
    let Some(worktree) = thread.worktree_path.as_deref() else {
        return Ok(false);
    };
    let restored = resolve(scope_cwd);
    if restored != resolve(worktree) {
        return Ok(false);
    }
    let all = others(view.conn())?;
    let by_id: HashMap<&ThreadId, &Other> = all.iter().map(|other| (&other.id, other)).collect();
    // The parents up to the thread, when the other is one of its subagents.
    let ancestors = |other: &Other| {
        let mut ancestors = Vec::new();
        let mut seen = HashSet::new();
        let mut current = Some(other);
        while let Some(candidate) = current
            && seen.insert(&candidate.id)
        {
            if !candidate.subagent {
                return None;
            }
            let parent = candidate.parent.clone()?;
            ancestors.push(parent.clone());
            if parent == thread.id {
                return Some(ancestors);
            }
            current = by_id.get(&parent).copied();
        }
        None
    };
    let scope_cwds = folders(
        view.conn(),
        "SELECT thread_id, json_extract(body, '$.cwd') FROM records WHERE kind = 'scope'",
    )?;
    // Errored sessions can still stream, and a session that hosts one thread opened in its folder.
    let session_cwds = folders(
        view.conn(),
        "SELECT b.thread_id, json_extract(s.body, '$.cwd')
         FROM provider_sessions AS s JOIN session_threads AS b ON b.session_id = s.id
         WHERE s.status <> 'stopped' AND json_extract(
           s.body, '$.capabilities.sessions.supportsMultipleProviderThreadsPerSession') = 0",
    )?;
    let mut checked: HashSet<String> = HashSet::new();
    let mut roots: HashMap<vanish_contracts::ProjectId, Option<String>> = HashMap::new();
    for other in all.iter().filter(|other| other.id != thread.id) {
        if other.worktree.as_deref() == Some(worktree)
            && is_stopped_peer(view, &other.id, ancestors(other).as_deref())?
        {
            continue;
        }
        let mut paths: Vec<String> = other.worktree.iter().cloned().collect();
        for known in [&scope_cwds, &session_cwds] {
            paths.extend(known.get(other.id.as_str()).into_iter().flatten().cloned());
        }
        if other.worktree.is_none() {
            let root = match roots.get(&other.project) {
                Some(root) => root.clone(),
                None => {
                    let root = view
                        .project(&other.project)?
                        .map(|project| project.workspace_root);
                    roots.insert(other.project.clone(), root.clone());
                    root
                }
            };
            let Some(root) = root else {
                return Ok(false);
            };
            paths.push(root);
        }
        for path in paths {
            if !checked.insert(path.clone()) {
                continue;
            }
            let cwd = resolve(&path);
            if cwd.starts_with(&restored) || restored.starts_with(&cwd) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn live_shell(shell: &OrchestrationV2ThreadShell) -> bool {
    shell
        .activity_run_status
        .as_ref()
        .is_some_and(Option::is_some)
        || matches!(
            shell.status.as_str(),
            "queued" | "preparing" | "starting" | "running" | "waiting"
        )
        || shell.pending_runtime_request.is_some()
        || !shell.pending_background_tasks.is_empty()
}

const WORKSPACE_ITEMS: [&str; 3] = ["command_execution", "file_change", "dynamic_tool"];

/// A thread in the same worktree that cannot write there any more: an idle side chat that only
/// answered questions, or a stopped subagent of this thread.
fn is_stopped_peer(
    view: &View<'_>,
    other_id: &ThreadId,
    ancestors: Option<&[ThreadId]>,
) -> Result<bool, Error> {
    let (Some(other), Some(shell)) = (
        view.thread(other_id)?,
        crate::read::thread_shell(view.conn(), other_id)?,
    ) else {
        return Ok(false);
    };
    let idle = shell.active_run_id.is_none();
    if other.lineage.side_chat == Some(true) && idle {
        let mut worked = false;
        for kind in WORKSPACE_ITEMS {
            worked |= !view.turn_items_of_type(other_id, kind)?.is_empty();
        }
        if !worked {
            return Ok(true);
        }
    }
    let native = thread_state::is_native_subagent_thread(&other);
    let runs = view.runs(other_id)?;
    // Native children can be runless; their completion is on the parent's task record.
    let status = shell.status.as_str();
    let status_stopped = matches!(status, "completed" | "interrupted" | "cancelled")
        || (native && status == "idle" && runs.is_empty());
    let (Some(ancestors), Some(parent), Some(ForkedFrom::Node(from))) = (
        ancestors,
        other.lineage.parent_thread_id.as_ref(),
        other.forked_from.as_ref(),
    ) else {
        return Ok(false);
    };
    if !status_stopped || !idle || live_shell(&shell) || !view.live_runs(other_id)?.is_empty() {
        return Ok(false);
    }
    let task: Option<OrchestrationV2Subagent> = view.subagent(&from.node_id)?.filter(|task| {
        task.thread_id == *parent && task.child_thread_id.as_ref() == Some(other_id)
    });
    let Some(task) = task else {
        return Ok(false);
    };
    let origin = if native {
        Origin::ProviderNative
    } else {
        Origin::AppOwned
    };
    if !stopped(&task.status) || task.origin != origin {
        return Ok(false);
    }
    if !native && task.status == ItemStatus::Completed {
        return Ok(true);
    }
    // Runless shells omit background work, and a stop can leave tool work unsettled.
    let open = view.open_turn_items(other_id)?.iter().any(|item| {
        let kind = item.item_type();
        (WORKSPACE_ITEMS.contains(&kind) || kind == "subagent")
            && matches!(
                item.item_status(),
                ItemStatus::Pending | ItemStatus::Running | ItemStatus::Waiting
            )
    });
    let busy = view.provider_threads(other_id)?.iter().any(|thread| {
        thread.status == ProviderThreadStatus::Active || !thread.pending_background_tasks.is_empty()
    });
    if open || busy {
        return Ok(false);
    }
    // Claude can keep a child's unattributed background commands on an ancestor's session.
    for ancestor in ancestors {
        let pending = view.provider_threads(ancestor)?.iter().any(|thread| {
            thread.provider_instance_id == task.provider_instance_id
                && !thread.pending_background_tasks.is_empty()
        });
        if pending {
            return Ok(false);
        }
    }
    Ok(true)
}
