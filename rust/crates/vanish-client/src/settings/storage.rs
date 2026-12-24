//! What a server's cleanup did, and the space its database can give back.

use vanish_contracts::{
    DatabaseStorageStatus, StorageCleanupReportEntry, StorageCleanupReportEntryKind as Kind,
};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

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

/// Whether it is worth telling: from 1 GiB on, for a database that cannot shrink by itself.
#[must_use]
pub fn worth_reclaiming(status: &DatabaseStorageStatus) -> bool {
    !status.incremental_vacuum_enabled && status.reclaimable_bytes >= GIB
}

/// How long the server is away, at 30 seconds for each GiB that stays.
#[must_use]
pub fn reclaim_minutes(status: &DatabaseStorageStatus) -> f64 {
    let kept = (status.database_bytes - status.reclaimable_bytes) / GIB;
    (kept / 2.0).ceil().max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_is_offered_from_one_gibibyte_on() {
        let status = |total: f64, free: f64, own: bool| DatabaseStorageStatus {
            database_bytes: total * GIB,
            reclaimable_bytes: free * GIB,
            incremental_vacuum_enabled: own,
            compact_command: String::new(),
            can_reclaim: None,
            reclaim_failure: None,
        };
        assert!(worth_reclaiming(&status(8.0, 1.0, false)));
        assert!(!worth_reclaiming(&status(8.0, 0.9, false)));
        assert!(!worth_reclaiming(&status(8.0, 4.0, true)));
        assert!((reclaim_minutes(&status(9.0, 4.0, false)) - 3.0).abs() < f64::EPSILON);
        assert!((reclaim_minutes(&status(1.5, 1.4, false)) - 1.0).abs() < f64::EPSILON);
    }
}
