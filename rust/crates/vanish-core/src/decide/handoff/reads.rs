//! The history rows a handoff reads (today's `ProjectionStore.getHandoffItems` and friends):
//! only what a handoff can use, and only as much of each row.

use std::collections::{BTreeMap, BTreeSet};

use vanish_contracts::{OrchestrationV2TurnItem, RunId, ThreadId, TurnItemId};
use vanish_db::rusqlite::{Connection, params_from_iter, types::Value};

use super::super::items::TurnItemExt;
use super::super::text::{utf16_len, utf16_prefix, utf16_suffix};
use super::history::HANDOFF_COMMAND_OUTPUT_CHARS;
use crate::model::Error;

/// One row of a history.
#[derive(Debug, Clone)]
pub(crate) enum HistoryItem {
    Item(Box<OrchestrationV2TurnItem>),
    /// A tool row too old to fit in a handoff: its body was never read.
    Unread {
        id: TurnItemId,
        run_id: Option<RunId>,
        ordinal: u64,
    },
    /// A row of a type a provider switch does not hand over.
    Skipped {
        id: TurnItemId,
    },
}

impl HistoryItem {
    pub(crate) fn id(&self) -> &TurnItemId {
        match self {
            Self::Item(item) => item.item_id(),
            Self::Unread { id, .. } | Self::Skipped { id } => id,
        }
    }

    pub(crate) fn item(&self) -> Option<&OrchestrationV2TurnItem> {
        match self {
            Self::Item(item) => Some(item),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadMode {
    /// Every row with its body.
    All,
    /// Tool rows past what a handoff can hold stay unread.
    Bounded,
    /// As `Bounded`, and only the types a provider switch hands over.
    Switch,
}

const HANDOFF_ITEM_TYPES: [&str; 9] = [
    "user_message",
    "assistant_message",
    "command_execution",
    "dynamic_tool",
    "web_search",
    "error",
    "run_interrupt_result",
    "file_change",
    "proposed_plan",
];

const HANDOFF_TOOL_TYPES: [&str; 4] = [
    "command_execution",
    "dynamic_tool",
    "web_search",
    "file_change",
];

// A handoff holds at most 64 KB and a message's ids and labels alone cost over 250 bytes, so the
// newest rows of one type can fill it.
const HANDOFF_TOOL_ITEMS_READ: usize = 256;

const HANDOFF_COMMAND_INPUT_CHARS: usize = 2_000;

fn invalid(error: vanish_contracts::check::Invalid) -> Error {
    Error::StoredRecord {
        table: "items",
        cause: error.to_string(),
    }
}

struct Key {
    row: i64,
    id: String,
    run_id: Option<String>,
    item_type: String,
    ordinal: i64,
}

/// The thread's rows by position. `run_ids` picks runs, `None` among them meaning the rows of no
/// run; without it every row is read.
pub(crate) fn history_items(
    conn: &Connection,
    thread_id: &ThreadId,
    run_ids: Option<&[Option<RunId>]>,
    mode: ReadMode,
) -> Result<Vec<HistoryItem>, Error> {
    if run_ids.is_some_and(<[_]>::is_empty) {
        return Ok(Vec::new());
    }
    let keys = keys(conn, thread_id, run_ids)?;
    let past = if mode == ReadMode::All {
        BTreeSet::new()
    } else {
        past_handoff(&keys)
    };
    let mut body = conn.prepare_cached("SELECT body FROM items WHERE row = ?1")?;
    let mut items = Vec::with_capacity(keys.len());
    for (index, key) in keys.into_iter().enumerate() {
        if mode == ReadMode::Switch && !HANDOFF_ITEM_TYPES.contains(&key.item_type.as_str()) {
            items.push(HistoryItem::Skipped {
                id: TurnItemId::new(key.id).map_err(invalid)?,
            });
        } else if past.contains(&index) {
            items.push(HistoryItem::Unread {
                id: TurnItemId::new(key.id).map_err(invalid)?,
                run_id: key.run_id.map(RunId::new).transpose().map_err(invalid)?,
                ordinal: u64::try_from(key.ordinal).unwrap_or_default(),
            });
        } else {
            let text: String = body.query_row([key.row], |row| row.get(0))?;
            let mut item: OrchestrationV2TurnItem =
                serde_json::from_str(&text).map_err(|error| Error::StoredRecord {
                    table: "items",
                    cause: error.to_string(),
                })?;
            compact(&mut item);
            items.push(HistoryItem::Item(Box::new(item)));
        }
    }
    Ok(items)
}

fn keys(
    conn: &Connection,
    thread_id: &ThreadId,
    run_ids: Option<&[Option<RunId>]>,
) -> Result<Vec<Key>, Error> {
    const COLUMNS: &str = "SELECT row, id, run_id, type, ordinal FROM items";
    let mut params = vec![Value::Text(thread_id.as_str().to_owned())];
    let sql = match run_ids {
        None => format!("{COLUMNS} WHERE thread_id = ?1 ORDER BY ordinal, id"),
        Some(run_ids) => {
            let ids: Vec<&str> = run_ids.iter().flatten().map(RunId::as_str).collect();
            let mut parts = Vec::new();
            if !ids.is_empty() {
                params.push(Value::Text(serde_json::Value::from(ids).to_string()));
                // `+` keeps SQLite on the run index instead of walking the whole thread.
                parts.push(format!(
                    "{COLUMNS} WHERE run_id IN (SELECT value FROM json_each(?2)) AND +thread_id = ?1"
                ));
            }
            if run_ids.iter().any(Option::is_none) {
                parts.push(format!("{COLUMNS} WHERE thread_id = ?1 AND run_id IS NULL"));
            }
            format!("{} ORDER BY ordinal, id", parts.join(" UNION ALL "))
        }
    };
    let mut statement = conn.prepare_cached(&sql)?;
    let mut rows = statement.query(params_from_iter(params))?;
    let mut keys = Vec::new();
    while let Some(row) = rows.next()? {
        keys.push(Key {
            row: row.get(0)?,
            id: row.get(1)?,
            run_id: row.get(2)?,
            item_type: row.get(3)?,
            ordinal: row.get(4)?,
        });
    }
    Ok(keys)
}

/// The newest rows of the given types in the given runs, newest first, from before `before`.
pub(crate) fn item_tail(
    conn: &Connection,
    thread_id: &ThreadId,
    run_ids: &[Option<RunId>],
    types: &[&str],
    limit: usize,
    before: Option<(u64, &TurnItemId)>,
) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
    if run_ids.is_empty() || types.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&str> = run_ids.iter().flatten().map(RunId::as_str).collect();
    let without_run = ids.len() < run_ids.len();
    let mut params = vec![
        Value::Text(thread_id.as_str().to_owned()),
        Value::Text(serde_json::Value::from(types.to_vec()).to_string()),
        Value::Text(serde_json::Value::from(ids).to_string()),
        Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)),
    ];
    let mut sql = String::from(
        "SELECT body FROM items WHERE thread_id = ?1 AND type IN (SELECT value FROM json_each(?2))",
    );
    if without_run {
        // Rows of no run open a thread, so the walk has no lower bound.
        sql.push_str(" AND (run_id IS NULL OR run_id IN (SELECT value FROM json_each(?3)))");
    } else {
        // The bound ends the walk at the runs' first rows.
        sql.push_str(
            " AND run_id IN (SELECT value FROM json_each(?3)) AND ordinal >= (SELECT MIN((SELECT MIN(ordinal) FROM items WHERE run_id = wanted.value)) FROM json_each(?3) AS wanted)",
        );
    }
    if let Some((ordinal, id)) = before {
        sql.push_str(" AND (ordinal, id) < (?5, ?6)");
        params.push(Value::Integer(i64::try_from(ordinal).unwrap_or(i64::MAX)));
        params.push(Value::Text(id.as_str().to_owned()));
    }
    sql.push_str(" ORDER BY ordinal DESC, id DESC LIMIT ?4");
    let mut statement = conn.prepare_cached(&sql)?;
    let mut rows = statement.query(params_from_iter(params))?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        let body: String = row.get(0)?;
        items.push(
            serde_json::from_str(&body).map_err(|error| Error::StoredRecord {
                table: "items",
                cause: error.to_string(),
            })?,
        );
    }
    Ok(items)
}

/// The positions of the tool rows older than the newest ones of their type.
fn past_handoff(keys: &[Key]) -> BTreeSet<usize> {
    let mut past = BTreeSet::new();
    let mut read: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, key) in keys.iter().enumerate().rev() {
        let item_type = key.item_type.as_str();
        if !HANDOFF_TOOL_TYPES.contains(&item_type) {
            continue;
        }
        let count = read.entry(item_type).or_default();
        if *count >= HANDOFF_TOOL_ITEMS_READ {
            past.insert(index);
        } else {
            *count += 1;
        }
    }
    past
}

fn limit_input(text: &mut String) {
    if utf16_len(text) > HANDOFF_COMMAND_INPUT_CHARS {
        *text = format!(
            "{}\n[truncated]",
            utf16_prefix(text, HANDOFF_COMMAND_INPUT_CHARS)
        );
    }
}

/// Drops what no handoff shows, so a long history does not hold whole tool outputs in memory.
/// Every item stays: fork visibility and coverage need them all.
fn compact(item: &mut OrchestrationV2TurnItem) {
    use OrchestrationV2TurnItem as Item;
    match item {
        Item::CommandExecution(command) => {
            limit_input(&mut command.input);
            // Some agents title a command with its whole text.
            if let Some(title) = &mut command.title {
                limit_input(title);
            }
            // One unit more than is kept, so that the cut is still seen.
            let keep = HANDOFF_COMMAND_OUTPUT_CHARS + 1;
            if let Some(output) = &mut command.output
                && utf16_len(output) > keep
            {
                *output = utf16_suffix(output, keep).to_owned();
            }
        }
        Item::FileChange(change) => {
            change.diff_str = None;
            change.old_str = None;
            change.new_str = None;
        }
        Item::DynamicTool(tool) => {
            tool.output = None;
            tool.input = serde_json::Value::Null;
        }
        Item::WebSearch(search) => {
            for result in search.results.iter_mut().flatten() {
                result.title = None;
                result.snippet = None;
            }
        }
        Item::Reasoning(reasoning) => reasoning.text = String::new(),
        Item::Subagent(task) => {
            task.progress = None;
            task.prompt = String::new();
            task.result = None;
        }
        _ => {}
    }
}
