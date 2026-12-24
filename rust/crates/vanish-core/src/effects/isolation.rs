//! Whether a file restore would reach only the thread's own work
//! (`CheckpointRestoreSafety.ts`). Checkpoints restore whole checkouts, which may have become
//! shared. Reads the file system, so it runs on a blocking thread.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2AppThreadForkedFrom, OrchestrationV2TurnItem, ThreadId,
};
use vanish_db::rusqlite::Connection;

use super::delivery::wire;
use crate::model::Error;
use crate::store::reads::{self, ThreadPlace};

pub(crate) const SHARED_WORKSPACE_RESTORE_MESSAGE: &str = "File restore requires an isolated worktree. This workspace may contain changes from another thread or a side chat. Rewind the conversation without restoring files instead, or delete side chats you no longer need.";

const UNFINISHED: [&str; 5] = ["queued", "preparing", "starting", "running", "waiting"];
/// Failed stays out: errored sessions can keep streaming into the worktree.
const STOPPED: [&str; 3] = ["completed", "interrupted", "cancelled"];

/// The path with its links resolved, as far as it exists.
fn resolve(path: &str) -> PathBuf {
    let mut cursor = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
    let mut trailing = Vec::new();
    let resolved = loop {
        if let Ok(found) = std::fs::canonicalize(&cursor) {
            break found;
        }
        let Some(name) = cursor.file_name().map(std::ffi::OsStr::to_os_string) else {
            break cursor;
        };
        trailing.push(name);
        if !cursor.pop() {
            break cursor;
        }
    };
    trailing
        .into_iter()
        .rev()
        .fold(resolved, |path, name| path.join(name))
}

fn overlap(left: &Path, right: &Path) -> bool {
    left.starts_with(right) || right.starts_with(left)
}

/// The threads between a subagent and `root`, nearest first. `None`: it is not one of its.
fn ancestors(
    places: &HashMap<&ThreadId, &ThreadPlace>,
    candidate: &ThreadPlace,
    root: &ThreadId,
) -> Option<Vec<ThreadId>> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut current = Some(candidate);
    while let Some(place) = current {
        if !seen.insert(&place.id) || !place.subagent {
            return None;
        }
        let parent = place.parent_id.as_ref()?;
        found.push(parent.clone());
        if parent == root {
            return Some(found);
        }
        current = places.get(parent).copied();
    }
    None
}

/// Whether a thread of the same worktree is done with it: an idle side chat that only answered,
/// or a subagent of the thread that has stopped and left nothing running.
fn stopped_peer(
    conn: &Connection,
    peer_id: &ThreadId,
    ancestors: Option<&[ThreadId]>,
) -> Result<bool, Error> {
    let Some(peer) = reads::thread(conn, peer_id)? else {
        return Ok(false);
    };
    let runs = reads::runs(conn, peer_id)?;
    let active = runs
        .iter()
        .any(|run| UNFINISHED.contains(&wire(&run.status).as_str()));
    if peer.lineage.side_chat == Some(true)
        && !active
        && !reads::turn_items(conn, peer_id)?.iter().any(touches_files)
    {
        return Ok(true);
    }
    let native = wire(&peer.lineage.relationship_to_parent) == "subagent"
        && wire(&peer.creation_source) == "provider";
    let status = runs
        .iter()
        .max_by_key(|run| run.ordinal)
        .map(|run| wire(&run.status));
    let stopped = match status {
        Some(status) => STOPPED.contains(&status.as_str()),
        None => native,
    };
    let providers = reads::provider_threads(conn, peer_id)?;
    let background = providers
        .iter()
        .any(|provider| !provider.pending_background_tasks.is_empty());
    let (Some(ancestors), Some(parent_id)) = (ancestors, peer.lineage.parent_thread_id.as_ref())
    else {
        return Ok(false);
    };
    let Some(OrchestrationV2AppThreadForkedFrom::Node(forked)) = &peer.forked_from else {
        return Ok(false);
    };
    if !stopped
        || active
        || background
        || !reads::pending_runtime_requests(conn, peer_id)?.is_empty()
    {
        return Ok(false);
    }
    let origin = if native {
        "provider_native"
    } else {
        "app_owned"
    };
    let Some(task) = reads::subagent(conn, &forked.node_id)?.filter(|task| {
        &task.thread_id == parent_id
            && task.child_thread_id.as_ref() == Some(peer_id)
            && STOPPED.contains(&wire(&task.status).as_str())
            && wire(&task.origin) == origin
    }) else {
        return Ok(false);
    };
    if !native && wire(&task.status) == "completed" {
        return Ok(true);
    }
    // A stop can leave tool work unsettled, so the records themselves are asked.
    let unsettled = reads::open_turn_items(conn, peer_id)?
        .iter()
        .any(|item| touches_files(item) || matches!(item, OrchestrationV2TurnItem::Subagent(_)));
    if unsettled
        || providers
            .iter()
            .any(|provider| wire(&provider.status) == "active")
    {
        return Ok(false);
    }
    // Claude can keep a child's unattributed background commands on an ancestor session.
    for ancestor in ancestors {
        let held = reads::provider_threads(conn, ancestor)?
            .iter()
            .any(|provider| {
                provider.provider_instance_id == task.provider_instance_id
                    && !provider.pending_background_tasks.is_empty()
            });
        if held {
            return Ok(false);
        }
    }
    Ok(true)
}

fn touches_files(item: &OrchestrationV2TurnItem) -> bool {
    matches!(
        item,
        OrchestrationV2TurnItem::CommandExecution(_)
            | OrchestrationV2TurnItem::FileChange(_)
            | OrchestrationV2TurnItem::DynamicTool(_)
    )
}

/// `task_worktrees`: the repository worktrees of the thread's task folder, which a restore
/// reaches too.
pub(crate) fn restore_isolated(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    scope_cwd: &str,
    task_worktrees: &[String],
) -> Result<bool, Error> {
    let Some(worktree) = thread.worktree_path.as_deref() else {
        return Ok(false);
    };
    // Storage cleanup may have removed the worktree; a rewind recreates it.
    let cwd = resolve(scope_cwd);
    if cwd != resolve(worktree) {
        return Ok(false);
    }
    let restored: Vec<PathBuf> = std::iter::once(cwd)
        .chain(task_worktrees.iter().map(|path| resolve(path)))
        .collect();
    let places = reads::thread_places(conn)?;
    let by_id: HashMap<&ThreadId, &ThreadPlace> =
        places.iter().map(|place| (&place.id, place)).collect();
    let mut folders: HashMap<ThreadId, Vec<String>> = HashMap::new();
    for (thread_id, folder) in reads::checkpoint_scope_cwds(conn)?
        .into_iter()
        .chain(reads::live_session_cwds(conn)?)
    {
        folders.entry(thread_id).or_default().push(folder);
    }
    let mut checked: HashSet<String> = HashSet::new();
    let mut roots = HashMap::new();
    for other in &places {
        if other.id == thread.id {
            continue;
        }
        if other.worktree.as_deref() == Some(worktree) {
            let above = ancestors(&by_id, other, &thread.id);
            if stopped_peer(conn, &other.id, above.as_deref())? {
                continue;
            }
        }
        let mut paths: Vec<String> = other.worktree.iter().cloned().collect();
        paths.extend(folders.remove(&other.id).unwrap_or_default());
        if other.worktree.is_none() {
            let root = match roots.get(&other.project_id) {
                Some(root) => Clone::clone(root),
                None => {
                    let root = reads::project(conn, &other.project_id)?
                        .map(|project| project.workspace_root);
                    roots.insert(other.project_id.clone(), root.clone());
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
            let resolved = resolve(&path);
            if restored.iter().any(|folder| overlap(folder, &resolved)) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
