//! What the usage screen asks of the rest of the server.

use indexmap::IndexMap;
use tokio::runtime::Handle;
use vanish_contracts::{DateTimeUtc, ModelSelection, ServerSettings, ThreadId};
use vanish_core::model::{Error, SettingsSource as _};
use vanish_db::rusqlite::{Connection, params};
use vanish_usage::{Chat, CodexTurn};

use super::records::Records;

pub(crate) struct UsageHost {
    pub(crate) records: Records,
    pub(crate) runtime: Handle,
}

/// The chats a query starts from, and with them their subagents, which have chats of their own.
fn family(of: &str) -> String {
    format!(
        "WITH RECURSIVE family (id, chat) AS (
           SELECT id, id FROM threads WHERE deleted_at IS NULL AND {of}
           UNION
           SELECT child.id, family.chat FROM family JOIN threads AS child ON child.parent_id = family.id
            WHERE json_extract(child.body, '$.lineage.relationshipToParent') = 'subagent')"
    )
}

fn chats(conn: &Connection, only: Option<&ThreadId>) -> Result<Vec<Chat>, Error> {
    let of = match only {
        Some(_) => "id = ?1",
        None => {
            "?1 IS NULL AND json_extract(body, '$.lineage.relationshipToParent') IS NOT 'subagent'"
        }
    };
    let only = params![only.map(|id| id.as_str())];
    let mut chats = IndexMap::new();
    let mut statement = conn.prepare_cached(&format!(
        "SELECT id, json_extract(body, '$.title'),
                iif(json_extract(body, '$.forkedFrom.type') = 'run', json_extract(body, '$.createdAt'), NULL)
           FROM threads WHERE deleted_at IS NULL AND {of}"
    ))?;
    let mut rows = statement.query(only)?;
    while let Some(row) = rows.next()? {
        let (id, made): (String, Option<String>) = (row.get(0)?, row.get(2)?);
        let Ok(thread_id) = ThreadId::new(id.clone()) else {
            continue;
        };
        let chat = Chat {
            thread_id,
            title: row.get(1)?,
            sessions: Vec::new(),
            since_ms: made.and_then(|made| Some(DateTimeUtc::parse(&made)?.epoch_millis())),
            busy: false,
        };
        chats.insert(id, chat);
    }
    // A native subagent has a session, but no chat: it belongs to the chat that owns it.
    let mut statement = conn.prepare_cached(&format!(
        "{} SELECT family.chat, session.native_id FROM family
              JOIN records AS session ON session.thread_id = family.id
             WHERE session.kind = 'provider_thread' AND session.native_id IS NOT NULL
            UNION
            SELECT family.chat, session.native_id FROM family
              JOIN records AS session ON session.owner_thread = family.id
             WHERE session.kind = 'provider_thread' AND session.native_id IS NOT NULL",
        family(of)
    ))?;
    let mut rows = statement.query(only)?;
    while let Some(row) = rows.next()? {
        if let Some(chat) = chats.get_mut(&row.get::<_, String>(0)?) {
            chat.sessions.push(row.get(1)?);
        }
    }
    let mut statement = conn.prepare_cached(&format!(
        "{} SELECT DISTINCT family.chat FROM family JOIN runs ON runs.thread_id = family.id
             WHERE runs.status IN ('preparing', 'starting', 'running', 'waiting')",
        family(of)
    ))?;
    let mut rows = statement.query(only)?;
    while let Some(row) = rows.next()? {
        if let Some(chat) = chats.get_mut(&row.get::<_, String>(0)?) {
            chat.busy = true;
        }
    }
    Ok(chats.into_values().collect())
}

impl vanish_usage::Host for UsageHost {
    fn settings(&self) -> Result<ServerSettings, String> {
        Ok((*self.records.settings.settings()).clone())
    }

    fn chats(&self, only: Option<&ThreadId>) -> Result<Vec<Chat>, String> {
        let only = only.cloned();
        let read = self
            .records
            .store
            .read(move |conn| chats(conn, only.as_ref()));
        self.runtime
            .block_on(read)
            .map_err(|error| error.to_string())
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::{Value, json};
    use vanish_core::store::Store;
    use vanish_db::Database;

    use super::*;

    fn insert(
        conn: &Connection,
        id: &str,
        parent: Option<&str>,
        relation: Option<&str>,
        more: &Value,
    ) {
        let mut body = json!({"title": id, "createdAt": "2026-08-01T11:00:00.000Z",
            "lineage": {"relationshipToParent": relation}});
        for (key, value) in more.as_object().unwrap() {
            body[key] = value.clone();
        }
        conn.execute(
            "INSERT INTO threads (id, project_id, parent_id, root_id, updated_at, body) VALUES (?1, 'p', ?2, 'chat', 0, ?3)",
            params![id, parent, body.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO records (thread_id, kind, id, native_id, body) VALUES (?1, 'provider_thread', ?1, ?2, '{}')",
            params![id, format!("session of {id}")],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn a_chat_has_the_sessions_of_its_subagents() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.sqlite");
        let store = Store::open(Database::open(&path).unwrap()).await.unwrap();
        let conn = Connection::open(&path).unwrap();
        insert(&conn, "chat", None, None, &json!({}));
        insert(&conn, "helper", Some("chat"), Some("subagent"), &json!({}));
        insert(
            &conn,
            "helper of helper",
            Some("helper"),
            Some("subagent"),
            &json!({}),
        );
        let from = json!({"forkedFrom": {"type": "run"}});
        insert(&conn, "fork", Some("chat"), Some("fork"), &from);
        conn.execute_batch(
            "INSERT INTO records (thread_id, kind, id, native_id, owner_thread, body)
             VALUES ('elsewhere', 'provider_thread', 'native', 'session of native', 'helper', '{}');
             INSERT INTO runs (id, thread_id, ordinal, status, body) VALUES ('run', 'helper of helper', 1, 'running', '{}');",
        )
        .unwrap();

        let read = async |only: Option<&'static str>| {
            let only = only.map(|id| ThreadId::new(id.to_owned()).unwrap());
            let read = store.read(move |conn| chats(conn, only.as_ref()));
            let mut found = Vec::new();
            for mut chat in read.await.unwrap() {
                chat.sessions.sort_unstable();
                found.push((
                    chat.title,
                    chat.sessions.join(", "),
                    chat.busy,
                    chat.since_ms,
                ));
            }
            found
        };
        let sessions =
            "session of chat, session of helper, session of helper of helper, session of native";
        let chat = ("chat".to_owned(), sessions.to_owned(), true, None);
        let fork = (
            "fork".to_owned(),
            "session of fork".to_owned(),
            false,
            Some(1_785_582_000_000),
        );
        assert_eq!(read(Some("chat")).await, std::slice::from_ref(&chat));
        assert_eq!(read(None).await, [chat, fork]);
        assert_eq!(read(Some("helper of helper")).await.len(), 1);
    }
}
