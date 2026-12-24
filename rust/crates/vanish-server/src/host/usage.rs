//! What the usage screen asks of the rest of the server.

use tokio::runtime::Handle;
use vanish_contracts::{ModelSelection, ServerSettings};
use vanish_core::model::SettingsSource as _;
use vanish_usage::CodexTurn;

use super::records::Records;

pub(crate) struct UsageHost {
    pub(crate) records: Records,
    pub(crate) runtime: Handle,
}

impl vanish_usage::Host for UsageHost {
    fn settings(&self) -> Result<ServerSettings, String> {
        Ok((*self.records.settings.settings()).clone())
    }

    /// Reads events, but only those of the threads that hold one of the turns.
    fn codex_turns(&self, native_turn_ids: &[String]) -> Result<Vec<CodexTurn>, String> {
        let ids = serde_json::to_string(native_turn_ids).map_err(|error| error.to_string())?;
        let read = self.records.store.read(move |conn| {
            let mut statement = conn.prepare_cached(
                "SELECT json_extract(turn.body, '$.nativeTurnRef.nativeId'), json_extract(attempt.body, '$.nativeThreadId'),
                        (SELECT json_extract(event.body, '$.payload.modelSelection')
                           FROM events AS event
                          WHERE event.thread_id = turn.thread_id
                            AND event.type = 'run.updated'
                            AND json_extract(event.body, '$.payload.status') = 'running'
                            AND json_extract(event.body, '$.payload.activeAttemptId') = attempt.id
                          ORDER BY event.seq LIMIT 1)
                   FROM records AS turn
                   LEFT JOIN records AS attempt
                     ON attempt.kind = 'attempt'
                    AND attempt.id = json_extract(turn.body, '$.runAttemptId')
                    AND attempt.thread_id = turn.thread_id
                    AND json_extract(attempt.body, '$.providerThreadId')
                        = json_extract(turn.body, '$.providerThreadId')
                  WHERE turn.kind = 'provider_turn'
                    AND json_extract(turn.body, '$.nativeTurnRef.driver') = 'codex'
                    AND json_extract(turn.body, '$.nativeTurnRef.nativeId')
                        IN (SELECT value FROM json_each(?1))",
            )?;
            let rows = statement.query_map([&ids], |row| {
                let selection: Option<String> = row.get(2)?;
                Ok(CodexTurn {
                    native_turn_id: row.get(0)?,
                    native_thread_id: row.get(1)?,
                    selection: selection
                        .and_then(|text| serde_json::from_str::<ModelSelection>(&text).ok()),
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        });
        self.runtime
            .block_on(read)
            .map_err(|error| error.to_string())
    }
}
