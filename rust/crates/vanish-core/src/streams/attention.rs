//! `orchestration.subscribeAttention` (DESIGN.md). Package B.
// Signatures from package 0. Package B implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::DateTimeUtc;
use vanish_db::rusqlite::Connection;

use crate::model::{Error, StoredEvent};

/// Writes the `attention` rows these events call for, in their transaction, and drops rows
/// past the limits. True when a row was written ([`crate::model::Publication::attention`]).
pub fn record(conn: &Connection, events: &[StoredEvent], now: DateTimeUtc) -> Result<bool, Error> {
    // Package B fills this in. Until then nothing asks for attention, so commits run.
    Ok(false)
}
