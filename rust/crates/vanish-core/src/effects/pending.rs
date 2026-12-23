//! Stand-ins for parts other packages have not delivered yet. Each goes away with its commit.

use vanish_contracts::{OrchestrationV2AppThread, OrchestrationV2Run};
use vanish_db::rusqlite::Connection;

use crate::model::Error;

/// Package D (`recovery::notes`): what a turn is told about work a stop or restart cut off.
#[derive(Debug, Default)]
pub(super) struct TurnNotes {
    pub text: String,
    pub restart_note_continuation: bool,
}

pub(super) fn turn_context_notes(
    _conn: &Connection,
    _thread: &OrchestrationV2AppThread,
    _run: &OrchestrationV2Run,
) -> Result<TurnNotes, Error> {
    Ok(TurnNotes::default())
}
