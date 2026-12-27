//! A snooze that ends when a pull request of the thread changes.

use serde::Serialize;

use crate::{DateTimeUtc, Read};

/// The `snoozedUntil` of a thread that sleeps until one of its pull requests changes:
/// 9999-12-31T23:59:59.001Z. A millisecond earlier is the snooze without an end, which an app of
/// version 0.1.0 shows for both.
pub const UNTIL_PULL_REQUEST_CHANGES: i64 = 253_402_300_799_001;

/// The change of a pull request that ended a snooze.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSnoozeNews {
    /// When it did, which `snoozedUntil` then says too. With another one there this is old.
    pub at: DateTimeUtc,
    /// For a person: "#12: approved".
    pub text: String,
}
