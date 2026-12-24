//! Which stored files a thread's history still names (`ProjectionStore.getThreadAttachmentIds`).

use std::collections::HashSet;

use serde_json::Value;
use vanish_contracts::ThreadId;
use vanish_db::rusqlite::{Connection, OptionalExtension as _, params};

use crate::model::Error;

/// Run ordinals of `?1` that live forks show, with and without the fork `?2`.
const SHOWN_BY_FORKS: &str = "WITH RECURSIVE showing (thread_id, deleted_at, through) AS (
    SELECT fork.id, fork.deleted_at, fork_run.ordinal
    FROM transfers AS t
    JOIN threads AS fork ON fork.id = t.target_thread_id
    JOIN runs AS fork_run ON fork_run.id = json_extract(fork.body, '$.forkedFrom.runId')
    WHERE t.source_thread_id = ?1 AND t.type = 'fork' AND fork_run.thread_id = ?1
      AND json_extract(fork.body, '$.forkedFrom.type') = 'run'
      AND json_extract(fork.body, '$.forkedFrom.threadId') = ?1
      AND json_extract(fork.body, '$.lineage.sideChat') IS NOT 1
    UNION
    SELECT child.id, child.deleted_at, showing.through
    FROM showing
    JOIN transfers AS t ON t.source_thread_id = showing.thread_id AND t.type = 'fork'
    JOIN threads AS child ON child.id = t.target_thread_id
    WHERE json_extract(child.body, '$.forkedFrom.type') = 'run'
      AND json_extract(child.body, '$.forkedFrom.threadId') = showing.thread_id
      AND json_extract(child.body, '$.lineage.sideChat') IS NOT 1)
  SELECT MAX(through), MAX(CASE WHEN thread_id <> ?2 THEN through END)
  FROM showing WHERE deleted_at IS NULL";

/// The deleted threads whose history `?1` shows, through any number of deleted forks.
const DELETED_SOURCES: &str = "WITH RECURSIVE source (thread_id) AS (
    SELECT json_extract(body, '$.forkedFrom.threadId') FROM threads
    WHERE id = ?1 AND json_extract(body, '$.forkedFrom.type') = 'run'
      AND json_extract(body, '$.lineage.sideChat') IS NOT 1
    UNION
    SELECT json_extract(thread.body, '$.forkedFrom.threadId')
    FROM source JOIN threads AS thread ON thread.id = source.thread_id
    WHERE thread.deleted_at IS NOT NULL
      AND json_extract(thread.body, '$.forkedFrom.type') = 'run'
      AND json_extract(thread.body, '$.lineage.sideChat') IS NOT 1)
  SELECT thread.id FROM source JOIN threads AS thread ON thread.id = source.thread_id
  WHERE thread.deleted_at IS NOT NULL";

/// The thread part of an attachment id.
fn segment(thread_id: &str) -> String {
    let mut segment = String::with_capacity(thread_id.len());
    for c in thread_id.trim().chars().flat_map(char::to_lowercase) {
        let c = if c.is_ascii_alphanumeric() || c == '_' {
            c
        } else {
            '-'
        };
        if c != '-' || !segment.ends_with('-') {
            segment.push(c);
        }
    }
    let ends = ['-', '_'];
    let mut segment: String = segment.trim_matches(ends).chars().take(80).collect();
    segment.truncate(segment.trim_end_matches(ends).len());
    if segment == "pending" {
        "_pending".to_owned()
    } else {
        segment
    }
}

/// `<segment>-<uuid>`, with an extension at times.
fn belongs(id: &str, segment: &str) -> bool {
    let Some(rest) = id
        .get(..segment.len())
        .filter(|start| !segment.is_empty() && start.eq_ignore_ascii_case(segment))
        .and_then(|_| id[segment.len()..].strip_prefix('-'))
    else {
        return false;
    };
    let parts: Vec<&str> = rest.split('-').collect();
    let hex =
        |part: &str, len: usize| part.len() == len && part.bytes().all(|b| b.is_ascii_hexdigit());
    let uuid = parts.len() >= 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&parts)
            .all(|(len, part)| hex(part, *len));
    uuid && match &parts[5..] {
        [] => true,
        [extension] => {
            (1..=10).contains(&extension.len())
                && extension.bytes().all(|b| b.is_ascii_alphanumeric())
        }
        _ => false,
    }
}

/// Every id of this thread anywhere in a tool result, also inside JSON held as text.
fn ids_in(value: &Value, segment: &str, depth: u8, found: &mut Vec<String>) {
    if depth > 8 {
        return;
    }
    match value {
        Value::String(text) if belongs(text, segment) => found.push(text.clone()),
        Value::String(text) if text.trim_start().starts_with(['{', '[']) => {
            if let Ok(inner) = serde_json::from_str::<Value>(text) {
                ids_in(&inner, segment, depth + 1, found);
            }
        }
        Value::Array(values) => values
            .iter()
            .for_each(|value| ids_in(value, segment, depth + 1, found)),
        Value::Object(values) => values
            .values()
            .for_each(|value| ids_in(value, segment, depth + 1, found)),
        _ => {}
    }
}

/// The ids named by the runs `from..=through`; a row of no run counts as ordinal -1.
fn of_runs(
    conn: &Connection,
    thread_id: &str,
    from: i64,
    through: i64,
) -> Result<Vec<String>, Error> {
    let ids = |sql: &str| -> Result<Vec<String>, Error> {
        let mut statement = conn.prepare_cached(sql)?;
        let ids = statement
            .query_map(params![thread_id, from, through], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    };
    let mut found = ids("SELECT json_extract(a.value, '$.id') FROM messages AS m,
           json_each(m.body, '$.attachments') AS a
         WHERE m.thread_id = ?1
           AND COALESCE((SELECT ordinal FROM runs WHERE id = m.run_id), -1) BETWEEN ?2 AND ?3")?;
    found.extend(ids(
        "SELECT json_extract(a.value, '$.id') FROM items AS i,
           json_each(i.body, '$.questionAnswer.attachmentsByQuestionId') AS q,
           json_each(q.value) AS a
         WHERE i.thread_id = ?1 AND i.type = 'user_input_request'
           AND COALESCE((SELECT ordinal FROM runs WHERE id = i.run_id), -1) BETWEEN ?2 AND ?3",
    )?);
    // Pages and apps are shown in place; a stopped recording is a few short fields. The other
    // tool results, which can be large, stay unread. CASE keeps SQLite to that order.
    let results = ids("SELECT json_extract(body, '$.output') FROM items
         WHERE thread_id = ?1 AND type = 'dynamic_tool' AND json_type(body, '$.output') IS NOT NULL
           AND CASE WHEN COALESCE((SELECT ordinal FROM runs WHERE id = items.run_id), -1)
                    BETWEEN ?2 AND ?3
             THEN CASE
               WHEN inline_output = 1 THEN body LIKE '%htmlRender%' OR body LIKE '%vanishMcpApp%'
                 OR body LIKE '%preview_recording_stop%'
               WHEN octet_length(body) <= 65536 THEN body LIKE '%preview_recording_stop%'
               ELSE 0 END
             ELSE 0 END")?;
    let segment = segment(thread_id);
    for result in results {
        ids_in(&Value::String(result), &segment, 0, &mut found);
    }
    Ok(found)
}

/// Named by the runs `from..=through` and by no earlier one.
fn unshown(
    conn: &Connection,
    thread_id: &str,
    from: i64,
    through: i64,
) -> Result<Vec<String>, Error> {
    let mut found = of_runs(conn, thread_id, from, through)?;
    if from > -1 && !found.is_empty() {
        let kept: HashSet<String> = of_runs(conn, thread_id, -1, from - 1)?
            .into_iter()
            .collect();
        found.retain(|id| !kept.contains(id));
    }
    Ok(found)
}

fn shown_by_forks(
    conn: &Connection,
    thread_id: &str,
    leaving: &str,
) -> Result<(Option<i64>, Option<i64>), Error> {
    Ok(conn
        .prepare_cached(SHOWN_BY_FORKS)?
        .query_row([thread_id, leaving], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?
        .unwrap_or((None, None)))
}

/// The attachments that go when this thread is deleted: its own, but for those a live fork
/// still shows, and those its deleted sources kept only for it. With
/// `include_shown_by_live_fork` it is everything the thread names, which is what a cleanup
/// must not remove.
pub fn thread_attachment_ids(
    conn: &Connection,
    thread_id: &ThreadId,
    include_shown_by_live_fork: bool,
) -> Result<Vec<String>, Error> {
    let id = thread_id.as_str();
    let after = |ordinal: Option<i64>| ordinal.map_or(-1, |ordinal| ordinal + 1);
    let from = if include_shown_by_live_fork {
        -1
    } else {
        after(shown_by_forks(conn, id, id)?.0)
    };
    let mut found = unshown(conn, id, from, i64::MAX)?;
    if !include_shown_by_live_fork {
        let mut statement = conn.prepare_cached(DELETED_SOURCES)?;
        let sources = statement
            .query_map([id], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        for source in sources {
            if let (Some(with_fork), without_fork) = shown_by_forks(conn, &source, id)? {
                found.extend(unshown(conn, &source, after(without_fork), with_fork)?);
            }
        }
    }
    let mut seen = HashSet::new();
    found.retain(|id| seen.insert(id.clone()));
    Ok(found)
}
