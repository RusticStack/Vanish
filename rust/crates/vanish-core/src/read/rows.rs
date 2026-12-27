//! The stored shell rows.

use std::collections::{HashMap, HashSet};

use indexmap::IndexSet;
use serde_json::{Map, Value};
use vanish_contracts::{OrchestrationV2AppThread, ThreadId};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, params};

use super::{search, shell};
use crate::model::Error;
use crate::store::reads;

pub(super) fn threads_of_session(conn: &Connection, session: &str) -> Result<Vec<ThreadId>, Error> {
    let mut statement =
        conn.prepare_cached("SELECT thread_id FROM session_threads WHERE session_id = ?1")?;
    let ids = statement
        .query_map([session], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids
        .into_iter()
        .filter_map(|id| ThreadId::new(id).ok())
        .collect())
}

fn forks_of(conn: &Connection, source: &str) -> Result<Vec<ThreadId>, Error> {
    let mut statement = conn.prepare_cached("SELECT thread_id FROM shell WHERE source = ?1")?;
    let ids = statement
        .query_map([source], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids
        .into_iter()
        .filter_map(|id| ThreadId::new(id).ok())
        .collect())
}

/// What the events of a write did to the item counts of threads. A thread without an entry has
/// as many as before.
#[derive(Debug, Default)]
pub struct ItemCounts(HashMap<ThreadId, Change>);

#[derive(Debug)]
enum Change {
    Added(u64),
    Unknown,
}

impl ItemCounts {
    pub(crate) fn add_one(&mut self, thread_id: &ThreadId) {
        if let Change::Added(added) = self.0.entry(thread_id.clone()).or_insert(Change::Added(0)) {
            *added += 1;
        }
    }

    pub(crate) fn count_again(&mut self, thread_id: &ThreadId) {
        self.0.insert(thread_id.clone(), Change::Unknown);
    }

    fn after(&self, thread_id: &ThreadId, before: shell::Items) -> Option<shell::Items> {
        let added = match self.0.get(thread_id) {
            None => 0,
            Some(Change::Added(added)) => *added,
            Some(Change::Unknown) => return None,
        };
        Some(shell::Items {
            own: before.own + added,
            visible: before.visible + added,
        })
    }
}

/// Without `counts` every thread's items are counted.
pub(super) fn refresh(
    conn: &Connection,
    mut threads: IndexSet<ThreadId>,
    counts: Option<&ItemCounts>,
) -> Result<(), Error> {
    let mut forks = HashSet::new();
    let mut at = 0;
    while let Some(thread_id) = threads.get_index(at).cloned() {
        at += 1;
        let previous: Option<(shell::Items, Stored)> = conn
            .prepare_cached(
                "SELECT items, json_extract(body, '$.visibleItemCount'), body, source, searched
                 FROM shell WHERE thread_id = ?1",
            )?
            .query_row([thread_id.as_str()], |row| {
                let items = shell::Items {
                    own: u64::try_from(row.get::<_, i64>(0)?).unwrap_or(0),
                    visible: u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                };
                let stored = Stored {
                    body: row.get(2)?,
                    source: row.get(3)?,
                    searched: row.get(4)?,
                };
                Ok((items, stored))
            })
            .optional()?;
        let Some(thread) = reads::thread(conn, &thread_id)? else {
            conn.prepare_cached("DELETE FROM shell WHERE thread_id = ?1")?
                .execute([thread_id.as_str()])?;
            conn.prepare_cached("DELETE FROM shell_wire WHERE thread_id = ?1")?
                .execute([thread_id.as_str()])?;
            continue;
        };
        let known = match (counts, &previous) {
            (Some(counts), Some((items, _))) if !forks.contains(&thread_id) => {
                counts.after(&thread_id, *items)
            }
            _ => None,
        };
        let row = shell::derive(conn, &thread, known)?;
        let searched = search::searchable(&thread);
        let (items, was) = previous.unzip();
        if was
            .as_ref()
            .map_or(searched, |was| was.searched != searched)
        {
            search::index_thread(conn, &thread_id, searched)?;
        }
        let next = Stored {
            body: serde_json::to_string(&row).map_err(stored)?,
            source: source_of(&thread).map(str::to_owned),
            searched,
        };
        if was.as_ref() != Some(&next) {
            write(conn, &thread_id, &next, row.item_count)?;
        }
        // A fork that shows these items counts them.
        if items.is_some_and(|items| items.own != row.item_count) {
            let found = forks_of(conn, thread_id.as_str())?;
            forks.extend(found.iter().cloned());
            threads.extend(found);
        }
    }
    Ok(())
}

fn source_of(thread: &OrchestrationV2AppThread) -> Option<&str> {
    match &thread.forked_from {
        Some(vanish_contracts::OrchestrationV2AppThreadForkedFrom::Run(fork))
            if thread.lineage.side_chat != Some(true) =>
        {
            Some(fork.thread_id.as_str())
        }
        _ => None,
    }
}

/// What `shell` holds of a thread beside its count, from which `shell_wire` follows.
#[derive(PartialEq)]
struct Stored {
    body: String,
    source: Option<String>,
    searched: bool,
}

fn write(
    conn: &Connection,
    thread_id: &ThreadId,
    row: &Stored,
    item_count: u64,
) -> Result<(), Error> {
    let (wire, slots) = template(serde_json::from_str(&row.body).map_err(stored)?)?;
    conn.prepare_cached(
        "INSERT INTO shell (thread_id, body, source, items, searched)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (thread_id) DO UPDATE SET
           body = ?2, source = ?3, items = ?4, searched = ?5",
    )?
    .execute(params![
        thread_id.as_str(),
        row.body,
        row.source,
        i64::try_from(item_count).unwrap_or(i64::MAX),
        row.searched,
    ])?;
    conn.prepare_cached(
        "INSERT INTO shell_wire (thread_id, wire, slots) VALUES (?1, ?2, ?3)
         ON CONFLICT (thread_id) DO UPDATE SET wire = ?2, slots = ?3",
    )?
    .execute(params![thread_id.as_str(), wire, slots])?;
    Ok(())
}

fn stored(error: serde_json::Error) -> Error {
    Error::StoredRecord {
        table: "shell",
        cause: error.to_string(),
    }
}

/// Stands for a slot in a stored wire row. JSON text never holds it: control characters are
/// escaped.
pub(crate) const SLOT: char = '\u{1}';
/// Parts the slots of a row.
pub(crate) const BETWEEN: char = '\u{1f}';

const INTERNED: [&str; 8] = [
    "id",
    "projectId",
    "providerInstanceId",
    "branch",
    "worktreePath",
    "activeProviderThreadId",
    "latestRunId",
    "activeRunId",
];

fn template(mut row: Map<String, Value>) -> Result<(String, String), Error> {
    // The contract's own compaction, so that the two cannot drift.
    vanish_contracts::compact_shell_thread_row(&mut row);
    slotted(Value::Object(row), &INTERNED, "modelSelection")
}

/// `row` as compact JSON, with each string a snapshot may intern taken out: those under `keys`,
/// the model under `selection`, and a thread's lineage and provider history.
pub(super) fn slotted(
    mut row: Value,
    keys: &[&str],
    selection: &str,
) -> Result<(String, String), Error> {
    let mut slots: Vec<String> = Vec::new();
    let mut take = |value: &mut Value| {
        if let Value::String(text) = value
            && text.encode_utf16().nth(1).is_some()
        {
            slots.push(Value::String(std::mem::take(text)).to_string());
            *value = Value::String(SLOT.to_string());
        }
    };
    if let Some(row) = row.as_object_mut() {
        for (key, value) in row.iter_mut() {
            match key.as_str() {
                "lineage" => {
                    for field in ["parentThreadId", "rootThreadId"] {
                        if let Some(value) = value.get_mut(field) {
                            take(value);
                        }
                    }
                }
                "providerInstanceHistory" => {
                    value
                        .as_array_mut()
                        .into_iter()
                        .flatten()
                        .for_each(&mut take);
                }
                key if key == selection => {
                    for field in ["instanceId", "model"] {
                        if let Some(value) = value.get_mut(field) {
                            take(value);
                        }
                    }
                }
                key if keys.contains(&key) => take(value),
                _ => {}
            }
        }
    }
    let text = serde_json::to_string(&row).map_err(stored)?;
    // A slot was written as the string holding the marker; it stands bare.
    let marker = serde_json::to_string(&SLOT.to_string()).map_err(stored)?;
    Ok((
        text.replace(&marker, &SLOT.to_string()),
        slots.join(&BETWEEN.to_string()),
    ))
}
