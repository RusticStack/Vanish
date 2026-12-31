//! What the server sends and wants, as the plain types beside this file.

use std::collections::BTreeSet;

use vanish_contracts::{
    OrchestrationV2CheckpointStatus as CheckpointStatus, OrchestrationV2TurnItem as Item,
    OrchestrationV2TurnItemStatus as ItemStatus, ProjectEntry, ProjectEntryKind,
    ProjectReadFileResult, ReviewDiffChangeType as ChangeType, ReviewDiffFileStat,
    ReviewDiffPreviewInputFile, ReviewDiffPreviewSource, ReviewDiffPreviewSourceKind as SourceKind,
};

use super::diff::{Answer, Listed};
use super::document::{Read, Refusal};
use super::patch::{self, Status};
use super::tree::Entry;
use crate::chat::ChatData;
use crate::{CommandError, Id};

#[must_use]
pub fn entries(sent: Vec<ProjectEntry>) -> Vec<Entry> {
    sent.into_iter()
        .map(|entry| Entry {
            path: entry.path,
            folder: entry.kind == ProjectEntryKind::Directory,
            ignored: entry.ignored == Some(true),
        })
        .collect()
}

/// `None` when there is no such file.
#[must_use]
pub fn read(sent: ProjectReadFileResult) -> Option<Read> {
    (sent.exists != Some(false)).then_some(Read {
        text: sent.contents,
        bytes: sent.byte_length,
        truncated: sent.truncated,
        read_only: sent.read_only == Some(true),
    })
}

/// What is behind a refusal to read or write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    ChangedOnDisk,
    Binary,
    NotAFile,
    /// The answer got lost: it may have happened.
    Unknown,
    /// The file system refused.
    Failed,
    /// Anything else, as the text for the user.
    Other(String),
}

#[must_use]
pub fn failure(error: &CommandError) -> Failure {
    let reason = match error {
        CommandError::ConnectionLost => return Failure::Unknown,
        CommandError::Refused { tag, .. } => tag.as_deref(),
        _ => None,
    };
    Failure::Other(match reason {
        Some("changed_on_disk") => return Failure::ChangedOnDisk,
        Some("binary_file") => return Failure::Binary,
        Some("path_not_file") => return Failure::NotAFile,
        Some("operation_failed") => return Failure::Failed,
        Some("workspace_path_outside_root") => {
            "The requested path is outside the workspace.".to_owned()
        }
        Some("resolved_path_outside_root") => {
            "The path resolves to a location outside the workspace.".to_owned()
        }
        _ => error.to_string(),
    })
}

/// Only errors known to precede a write can prove that the file is unchanged.
#[must_use]
pub fn write_failure(error: &CommandError) -> Refusal {
    let reason = error.to_string();
    match error {
        CommandError::Busy | CommandError::NotConnected(_) => Refusal::Rejected(reason),
        CommandError::ConnectionLost => Refusal::Unknown(reason),
        CommandError::Refused { tag: Some(tag), .. } => match tag.as_str() {
            "changed_on_disk" | "binary_file" | "path_not_file" => Refusal::ChangedOnDisk,
            "workspace_path_outside_root" | "resolved_path_outside_root" => {
                Refusal::Rejected(reason)
            }
            _ => Refusal::Failed(reason),
        },
        _ => Refusal::Failed(reason),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a number of lines"
)]
fn lines(sent: f64) -> u32 {
    sent.max(0.0) as u32
}

#[must_use]
pub fn listed(stat: ReviewDiffFileStat) -> Listed {
    let status = match stat.change_type {
        Some(ChangeType::New) => Status::Added,
        Some(ChangeType::Deleted) => Status::Deleted,
        Some(ChangeType::RenamePure | ChangeType::RenameChanged) => Status::Renamed,
        Some(ChangeType::Change) => Status::Modified,
        None if stat.previous_path.is_some() => Status::Renamed,
        None => Status::Modified,
    };
    Listed {
        path: stat.path,
        previous: stat.previous_path,
        status,
        added: lines(stat.additions),
        deleted: lines(stat.deletions),
        version: stat.fingerprint,
    }
}

#[must_use]
pub fn change_type(listed: &Listed) -> ChangeType {
    match listed.status {
        Status::Modified => ChangeType::Change,
        Status::Added => ChangeType::New,
        Status::Deleted => ChangeType::Deleted,
        Status::Renamed if listed.added + listed.deleted == 0 => ChangeType::RenamePure,
        Status::Renamed => ChangeType::RenameChanged,
    }
}

/// A file to ask the patch of.
#[must_use]
pub fn wanted(listed: &Listed, source: SourceKind) -> ReviewDiffPreviewInputFile {
    ReviewDiffPreviewInputFile {
        path: listed.path.clone(),
        previous_path: listed.previous.clone(),
        source_kind: source,
        change_type: Some(change_type(listed)),
    }
}

/// A group normally has one source per file. A cut affects only the last file of its source.
pub fn answers(sources: &[ReviewDiffPreviewSource]) -> Result<Vec<Answer>, String> {
    let mut answers = Vec::with_capacity(sources.len());
    for source in sources {
        if source.diff.trim().is_empty() {
            continue;
        }
        let files =
            patch::read(&source.diff).map_err(|_| "This diff could not be read.".to_owned())?;
        let last = files.len();
        answers.extend(files.into_iter().enumerate().map(|(index, diff)| Answer {
            path: diff.path.clone(),
            diff,
            cut: source.truncated && index + 1 == last,
        }));
    }
    Ok(answers)
}

/// A turn whose changes can be compared.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    pub number: u32,
    /// Its end, in epoch milliseconds.
    pub at: i64,
    /// Changed files, and lines in them.
    pub files: u64,
    pub lines: u64,
}

/// The turns of a chat with a checkpoint, the newest first. Those a revert discarded are left out,
/// and those that left no snapshot, neither of the folder nor of a repository in it.
#[must_use]
pub fn turns(chat: &ChatData) -> Vec<Turn> {
    let kept: BTreeSet<&str> = chat
        .checkpoints
        .values()
        .filter(|point| point.status == CheckpointStatus::Ready)
        .filter_map(|point| Some(point.run_id.as_ref()?.as_str()))
        .collect();
    let mut turns: Vec<Turn> = chat
        .checkpoints
        .values()
        .filter(|point| match &point.run_id {
            Some(run) if point.status == CheckpointStatus::Missing => kept.contains(run.as_str()),
            Some(_) => point.status != CheckpointStatus::Stale,
            None => false,
        })
        .filter_map(|point| {
            let listed = || {
                point
                    .files
                    .iter()
                    .map(|file| file.additions + file.deletions)
                    .sum()
            };
            let total = point.files_total.as_ref();
            Some(Turn {
                number: u32::try_from(point.app_run_ordinal?).ok()?,
                at: point.captured_at.epoch_millis(),
                files: total.map_or(point.files.len() as u64, |total| total.count),
                lines: total.map_or_else(listed, |total| total.additions + total.deletions),
            })
        })
        .collect();
    turns.sort_by_key(|turn| std::cmp::Reverse((turn.number, turn.at)));
    turns.dedup_by_key(|turn| turn.number);
    turns
}

/// Whether one of these items is work that may have changed files, and is done.
#[must_use]
pub fn may_have_written(chat: &ChatData, items: &BTreeSet<Id>) -> bool {
    items.iter().any(|id| {
        let status = match chat.turn_items.get(id).map(|item| &**item) {
            Some(Item::CommandExecution(item)) => item.status,
            Some(Item::FileChange(item)) => item.status,
            Some(Item::DynamicTool(item)) => item.status,
            Some(Item::Subagent(item)) => item.status,
            _ => return false,
        };
        !matches!(
            status,
            ItemStatus::Pending | ItemStatus::Running | ItemStatus::Waiting
        )
    })
}

#[cfg(test)]
mod tests {
    use vanish_contracts::methods;
    use vanish_rpc::{CallError, Cause};

    use super::*;

    #[test]
    fn a_refusal_is_known_by_the_reason_the_server_names() {
        let known = |reason: &str| {
            let sent = serde_json::json!({
                "_tag": "ProjectReadFileError",
                "failure": reason,
                "message": "Failed to read workspace file 'a'.",
            });
            let error = serde_json::value::to_raw_value(&sent).unwrap();
            let error = CallError::Failed(vec![Cause::Fail { error }]);
            failure(&CommandError::from_call::<methods::ProjectsReadFile>(
                &error,
            ))
        };
        assert_eq!(known("binary_file"), Failure::Binary);
        assert_eq!(known("path_not_file"), Failure::NotAFile);
        assert_eq!(known("changed_on_disk"), Failure::ChangedOnDisk);
        assert_eq!(known("operation_failed"), Failure::Failed);
    }

    #[test]
    fn a_write_failure_alone_does_not_prove_that_nothing_was_written() {
        let refusal = |tag: &str| CommandError::Refused {
            tag: Some(tag.to_owned()),
            message: "Failed to write the file.".to_owned(),
        };
        for tag in ["changed_on_disk", "binary_file", "path_not_file"] {
            assert_eq!(write_failure(&refusal(tag)), Refusal::ChangedOnDisk);
        }
        for error in [
            refusal("operation_failed"),
            refusal("unknown"),
            CommandError::Unreadable("bad reply".to_owned()),
            CommandError::Unconfirmed("host".to_owned()),
            CommandError::Stopped,
        ] {
            assert_eq!(write_failure(&error), Refusal::Failed(error.to_string()));
        }
        for error in [
            refusal("workspace_path_outside_root"),
            refusal("resolved_path_outside_root"),
            CommandError::Busy,
            CommandError::NotConnected("host".to_owned()),
        ] {
            assert_eq!(write_failure(&error), Refusal::Rejected(error.to_string()));
        }
        assert!(matches!(
            write_failure(&CommandError::ConnectionLost),
            Refusal::Unknown(_)
        ));
    }

    #[test]
    fn turns_that_left_no_snapshot_are_not_offered() {
        let recorded = include_str!("../../tests/fixtures/thread-projection.json");
        let mut projection: serde_json::Value = serde_json::from_str(recorded).unwrap();
        let point = |id: &str, turn: u64, root: bool, status: &str| {
            serde_json::json!({
                "id": id, "threadId": "thread", "scopeId": if root { "root" } else { "repository" },
                "runId": format!("run-{turn}"), "nodeId": "node", "parentCheckpointId": null,
                "ordinalWithinScope": turn, "appRunOrdinal": root.then_some(turn),
                "ref": id, "status": status, "files": [],
                "capturedAt": "2026-12-27T12:00:00.000Z",
            })
        };
        projection["checkpoints"] = serde_json::json!([
            point("saved", 1, true, "ready"),
            point("off", 2, true, "missing"),
            // A plain folder with a repository in it.
            point("folder", 3, true, "missing"),
            point("inside", 3, false, "ready"),
        ]);
        let chat = ChatData::from_projection(serde_json::from_value(projection).unwrap());
        let numbers: Vec<u32> = turns(&chat).iter().map(|turn| turn.number).collect();
        assert_eq!(numbers, [3, 1]);
    }

    fn source(diff: &str, truncated: bool) -> ReviewDiffPreviewSource {
        serde_json::from_value(serde_json::json!({
            "id": "working-tree", "kind": "working-tree", "title": "Changes",
            "baseRef": null, "headRef": null, "diff": diff, "diffHash": "hash", "truncated": truncated,
        }))
        .unwrap()
    }

    #[test]
    fn a_group_uses_every_returned_source_without_rereading_its_files() {
        let mut diff = crate::files::diff::Diff::new(true, true, false);
        diff.list(
            ["a", "b", "c"]
                .map(|path| Listed {
                    path: path.to_owned(),
                    added: 1,
                    ..Listed::default()
                })
                .into(),
        );
        let groups = diff.reads(0);
        assert_eq!(groups.len(), 1);
        let sources = [
            source("diff --git a/b b/b\n@@ -0,0 +1 @@\n+second\n", true),
            source("diff --git a/a b/a\n@@ -0,0 +1 @@\n+first\n", false),
            source("diff --git a/c b/c\n@@ -0,0 +1 @@\n+third\n", false),
        ];
        diff.answered(&groups[0], answers(&sources).unwrap());
        assert!(diff.reads(0).is_empty());
        assert_eq!(
            [0, 1, 2].map(|i| diff.header(i).unwrap().cut),
            [false, true, false]
        );
        assert!(diff.draw().contains("+third"));
    }

    #[test]
    fn the_last_file_of_a_cut_patch_is_cut() {
        let patch =
            "diff --git a/a b/a\n@@ -1 +1 @@\n-x\n+y\ndiff --git a/b b/b\n@@ -1 +1 @@\n-x\n";
        let cut: Vec<bool> = answers(&[source(patch, true)])
            .unwrap()
            .iter()
            .map(|file| file.cut)
            .collect();
        assert_eq!(cut, [false, true]);
        assert_eq!(answers(&[]), Ok(Vec::new()));
        assert_eq!(answers(&[source("\n", false)]), Ok(Vec::new()));
        assert!(answers(&[source("no diff", false)]).is_err());
    }

    #[test]
    fn a_renamed_file_without_changes_is_asked_for_as_one() {
        let stat = |additions| ReviewDiffFileStat {
            path: "b".to_owned(),
            previous_path: Some("a".to_owned()),
            change_type: None,
            additions,
            deletions: 0.0,
            fingerprint: None,
        };
        assert_eq!(change_type(&listed(stat(0.0))), ChangeType::RenamePure);
        assert_eq!(change_type(&listed(stat(2.0))), ChangeType::RenameChanged);
    }
}
