//! The `orchestration.*` methods that are not the core's own.

use std::fs::File;
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

use vanish_contracts::{
    OrchestrationGetFullThreadDiffError, OrchestrationGetFullThreadDiffInput,
    OrchestrationGetFullThreadDiffResult, OrchestrationGetTurnDiffError,
    OrchestrationGetTurnDiffInput, OrchestrationGetWorkflowScriptError,
    OrchestrationGetWorkflowScriptErrorReason as Reason, OrchestrationV2ForceStopThreadError,
    OrchestrationV2ForceStopThreadInput, OrchestrationV2ForceStopThreadResult,
    OrchestrationV2GetNativeChildWorkError, OrchestrationV2GetNativeChildWorkInput,
    OrchestrationV2GetNativeChildWorkResult, OrchestrationV2GetShellSnapshotError,
    OrchestrationV2GetWorkflowScriptInput, OrchestrationV2GetWorkflowScriptResult,
    OrchestrationV2GetWorktreeThreadIdsInput, OrchestrationV2StopWorkflowError,
    OrchestrationV2StopWorkflowInput, OrchestrationV2WorktreeThreadIds,
};
use vanish_core::store::reads;

use crate::diffs::Range;
use crate::rpc::{blocking, joined};
use crate::server::Server;

const SCRIPT_MAX_BYTES: u64 = 256 * 1024;

pub(super) async fn turn_diff(
    server: Arc<Server>,
    input: OrchestrationGetTurnDiffInput,
) -> Result<OrchestrationGetFullThreadDiffResult, OrchestrationGetTurnDiffError> {
    let range = Range {
        thread: input.thread_id,
        from: input.from_turn_count,
        to: input.to_turn_count,
        ignore_whitespace: input.ignore_whitespace.unwrap_or(true),
    };
    server
        .diffs
        .between(range)
        .await
        .map_err(|error| OrchestrationGetTurnDiffError {
            tag: Default::default(),
            message: "Failed to load turn diff".to_owned(),
            cause: Some(error.to_string().into()),
        })
}

pub(super) async fn thread_diff(
    server: Arc<Server>,
    input: OrchestrationGetFullThreadDiffInput,
) -> Result<OrchestrationGetFullThreadDiffResult, OrchestrationGetFullThreadDiffError> {
    let range = Range {
        thread: input.thread_id,
        from: 0,
        to: input.to_turn_count,
        ignore_whitespace: input.ignore_whitespace.unwrap_or(true),
    };
    let diff = server.diffs.between(range).await;
    diff.map_err(|error| OrchestrationGetFullThreadDiffError {
        tag: Default::default(),
        message: "Failed to load full thread diff".to_owned(),
        cause: Some(error.to_string().into()),
    })
}

pub(super) async fn worktree_threads(
    server: Arc<Server>,
    input: OrchestrationV2GetWorktreeThreadIdsInput,
) -> Result<OrchestrationV2WorktreeThreadIds, OrchestrationV2GetShellSnapshotError> {
    let found = blocking(move || {
        server
            .disk
            .task_folders
            .worktree_thread_ids(&input.worktree_path)
    })
    .await;
    let thread_ids = found.map_err(|error| OrchestrationV2GetShellSnapshotError {
        tag: Default::default(),
        message: "Failed to load the worktree's threads".to_owned(),
        cause: Some(error.to_string().into()),
    })?;
    Ok(OrchestrationV2WorktreeThreadIds { thread_ids })
}

pub(super) async fn force_stop(
    server: Arc<Server>,
    input: OrchestrationV2ForceStopThreadInput,
) -> Result<OrchestrationV2ForceStopThreadResult, OrchestrationV2ForceStopThreadError> {
    // A stop is not left half done when the window closes.
    let stop = tokio::spawn(async move { server.stopping.force(input).await });
    joined(stop).await
}

pub(super) async fn stop_workflow(
    server: Arc<Server>,
    input: OrchestrationV2StopWorkflowInput,
) -> Result<(), OrchestrationV2StopWorkflowError> {
    server.stopping.workflow(input).await
}

/// What the children of Antigravity's own subagents did. The other providers' children are chats
/// that a client reads as such.
pub(super) async fn native_child_work(
    server: Arc<Server>,
    input: OrchestrationV2GetNativeChildWorkInput,
) -> Result<OrchestrationV2GetNativeChildWorkResult, OrchestrationV2GetNativeChildWorkError> {
    let thread_id = input.thread_id.clone();
    let task = server
        .records
        .store
        .read(move |conn| reads::subagent_of_child(conn, &thread_id))
        .await;
    let cause = match task {
        Ok(Some(task)) if task.driver.as_str() == "antigravity" => {
            "Reading Antigravity's own subagents is not available yet in this server.".to_owned()
        }
        Ok(_) => {
            return Ok(OrchestrationV2GetNativeChildWorkResult {
                children: Vec::new(),
            });
        }
        Err(error) => error.to_string(),
    };
    Err(OrchestrationV2GetNativeChildWorkError {
        tag: Default::default(),
        thread_id: input.thread_id,
        cause: Some(cause.into()),
    })
}

/// A script Claude Code wrote for a workflow. Only inside its own folder, whose rights keep
/// others out.
pub(super) async fn workflow_script(
    server: Arc<Server>,
    input: OrchestrationV2GetWorkflowScriptInput,
) -> Result<OrchestrationV2GetWorkflowScriptResult, OrchestrationGetWorkflowScriptError> {
    let root = server.environment.home.join(".claude").join("projects");
    blocking(move || {
        read_script(&root, &input.script_path).map_err(|reason| {
            OrchestrationGetWorkflowScriptError {
                tag: Default::default(),
                reason,
                script_path: input.script_path.clone(),
                cause: None,
            }
        })
    })
    .await
}

fn read_script(root: &Path, path: &str) -> Result<OrchestrationV2GetWorkflowScriptResult, Reason> {
    let is_script = |path: &Path| path.extension().is_some_and(|extension| extension == "js");
    let asked = Path::new(path);
    if !asked.is_absolute() || !is_script(asked) {
        return Err(Reason::InvalidPath);
    }
    let root = root.canonicalize().map_err(|_| Reason::RootUnavailable)?;
    // Folders inside can still hold links that lead out.
    let real = asked.canonicalize().map_err(|_| Reason::NotFound)?;
    if !real.starts_with(&root) {
        return Err(Reason::OutsideRoot);
    }
    if !is_script(&real) {
        return Err(Reason::NotJs);
    }
    if !real.metadata().is_ok_and(|found| found.is_file()) {
        return Err(Reason::NotRegularFile);
    }
    let mut bytes = Vec::new();
    let file = File::open(&real).map_err(|_| Reason::ReadFailed)?;
    file.take(SCRIPT_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Reason::ReadFailed)?;
    let truncated = bytes.len() as u64 > SCRIPT_MAX_BYTES;
    if truncated {
        bytes.truncate(bytes.len() - 1);
    }
    Ok(OrchestrationV2GetWorkflowScriptResult {
        script_path: vanish_workspace::paths::text(&real),
        contents: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_outside_the_folder_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("projects");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("a.js"), "1").unwrap();
        std::fs::write(folder.path().join("b.js"), "2").unwrap();
        let read = |path: std::path::PathBuf| read_script(&root, path.to_str().unwrap());
        assert_eq!(read(root.join("a.js")).unwrap().contents, "1");
        assert!(matches!(
            read(root.join("..").join("b.js")),
            Err(Reason::OutsideRoot)
        ));
        assert!(matches!(read(root.join("a.txt")), Err(Reason::InvalidPath)));
    }
}
