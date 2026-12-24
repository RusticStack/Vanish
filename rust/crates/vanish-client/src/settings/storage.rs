//! What a server's cleanup did.

use vanish_contracts::{StorageCleanupReportEntry, StorageCleanupReportEntryKind as Kind};

/// What a line of the report is about.
#[must_use]
pub fn entry_name(entry: &StorageCleanupReportEntry) -> String {
    match entry.kind {
        Kind::BrowserArtifacts => "Browser artifacts".to_owned(),
        Kind::Logs => "Rotated logs".to_owned(),
        Kind::Worktree => match &entry.path {
            None => "Worktrees".to_owned(),
            // A folder no thread is known for is named whole.
            Some(path) if entry.thread_id.is_none() => path.clone(),
            Some(path) => super::projects::name(path),
        },
    }
}
