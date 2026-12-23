//! Client queries (`ProjectionStore.ts` reads, paging, search, find, `WireProjection.ts`)
//! and the read tables only they use: `shell` and `search`. Package B.
// Signatures from package 0. Package B implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::{DateTimeUtc, ThreadId};
use vanish_db::rusqlite::Connection;

use crate::model::{Error, StoredEvent};

/// Brings the shell and search rows of these events up to date. [`crate::store::Tx::commit`]
/// and `write` call it in their transaction, after the record rows are written.
pub fn apply_derived(
    conn: &Connection,
    events: &[StoredEvent],
    now: DateTimeUtc,
) -> Result<(), Error> {
    // Package B fills this in. Until then there is nothing to derive, so commits run.
    Ok(())
}

/// The same for whole threads written without events ([`crate::store::Tx::load`], imports).
pub fn rebuild_derived(
    conn: &Connection,
    thread_ids: &[ThreadId],
    now: DateTimeUtc,
) -> Result<(), Error> {
    // Package B fills this in. Until then there is nothing to derive, so loads run.
    Ok(())
}
