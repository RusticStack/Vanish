//! Where a turn item sits in its thread (`TurnItemPositionStore.ts`). Each run owns a range of a
//! million positions. A position is kept in `items`, or in `positions` until the item is written.

use vanish_contracts::{RunId, ThreadId, TurnItemId};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, params};

use super::rows;
use crate::model::Error;

const RUN_RANGE: u64 = 1_000_000;

/// Where a new item goes within its run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ItemPlacement {
    #[default]
    Append,
    /// The run's first position while it is free, ahead of the items already there.
    RunStart,
    /// An item with no run goes after the items of the newest run that left the queue.
    NewestRun,
}

pub(super) struct Place<'a> {
    pub thread_id: &'a str,
    pub item_id: &'a str,
    pub run_id: Option<&'a str>,
    /// Known when the run is part of the same batch and not yet stored.
    pub run_ordinal: Option<u64>,
    pub placement: ItemPlacement,
    /// Keep a position outside the run's range: a queued steer keeps its place until it runs.
    pub keep_existing: bool,
    pub move_to_end: bool,
}

/// The item's position, taken now if it has none or must move.
pub(super) fn place(conn: &Connection, place: &Place<'_>) -> Result<u64, Error> {
    let current: Option<(u64, bool)> = conn
        .prepare_cached(
            "SELECT ordinal, 1 FROM items WHERE id = ?2 AND thread_id = ?1
             UNION ALL
             SELECT ordinal, 0 FROM positions WHERE thread_id = ?1 AND item_id = ?2",
        )?
        .query_row([place.thread_id, place.item_id], |row| {
            Ok((rows::unsigned(row.get(0)?), row.get(1)?))
        })
        .optional()?;
    let base = || base(conn, place);
    let base = match current {
        Some((ordinal, _)) => {
            let may_leave_range =
                !place.keep_existing && (place.run_id.is_some() || place.run_ordinal.is_some());
            if !place.move_to_end && !may_leave_range {
                return Ok(ordinal);
            }
            let base = base()?;
            let stays = if place.move_to_end {
                last(conn, place.thread_id, base.unwrap_or(0))? == Some(ordinal)
            } else {
                base.is_none_or(|base| (base..base + RUN_RANGE).contains(&ordinal))
            };
            if stays {
                return Ok(ordinal);
            }
            base
        }
        None => base()?,
    };
    let low = base.unwrap_or(0);
    let free = place.placement == ItemPlacement::RunStart && !taken(conn, place.thread_id, low)?;
    let ordinal = if free {
        low
    } else {
        last(conn, place.thread_id, low)?.unwrap_or(low) + 1
    };
    let values = params![place.thread_id, place.item_id, rows::int(ordinal)];
    if current.is_some_and(|(_, stored)| stored) {
        rows::execute(
            conn,
            "UPDATE items SET ordinal = ?3 WHERE id = ?2 AND thread_id = ?1",
            values,
        )?;
    } else {
        rows::execute(
            conn,
            "INSERT OR REPLACE INTO positions (thread_id, item_id, ordinal) VALUES (?1, ?2, ?3)",
            values,
        )?;
    }
    Ok(ordinal)
}

/// The first position of the item's run, if it has one.
fn base(conn: &Connection, place: &Place<'_>) -> Result<Option<u64>, Error> {
    let ordinal: Option<i64> = match (place.run_ordinal, place.placement) {
        (Some(ordinal), _) => return Ok(Some(ordinal * RUN_RANGE)),
        (None, ItemPlacement::NewestRun) => conn
            .prepare_cached(
                "SELECT MAX(ordinal) FROM runs WHERE thread_id = ?1 AND status <> 'queued'",
            )?
            .query_row([place.thread_id], |row| row.get(0))?,
        (None, _) => match place.run_id {
            Some(run_id) => conn
                .prepare_cached("SELECT ordinal FROM runs WHERE id = ?1 AND thread_id = ?2")?
                .query_row([run_id, place.thread_id], |row| row.get(0))
                .optional()?,
            None => None,
        },
    };
    Ok(ordinal.map(|ordinal| rows::unsigned(ordinal) * RUN_RANGE))
}

/// The highest position in the range that starts at `low`.
fn last(conn: &Connection, thread_id: &str, low: u64) -> Result<Option<u64>, Error> {
    let found: Option<i64> = conn
        .prepare_cached(
            "SELECT MAX(ordinal) FROM (
               SELECT MAX(ordinal) AS ordinal FROM items
                 WHERE thread_id = ?1 AND ordinal BETWEEN ?2 AND ?3
               UNION ALL
               SELECT MAX(ordinal) FROM positions
                 WHERE thread_id = ?1 AND ordinal BETWEEN ?2 AND ?3)",
        )?
        .query_row(
            params![thread_id, rows::int(low), rows::int(low + RUN_RANGE - 1)],
            |row| row.get(0),
        )?;
    Ok(found.map(rows::unsigned))
}

fn taken(conn: &Connection, thread_id: &str, ordinal: u64) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM items WHERE thread_id = ?1 AND ordinal = ?2)
               OR EXISTS (SELECT 1 FROM positions WHERE thread_id = ?1 AND ordinal = ?2)",
        )?
        .query_row(params![thread_id, rows::int(ordinal)], |row| row.get(0))?)
}

impl super::Tx<'_> {
    /// Takes the position of an item that will be written later, such as a held streaming
    /// message. The same item keeps what it got (`TurnItemPositionStore.allocate`).
    pub fn allocate_turn_item_position(
        &mut self,
        thread_id: &ThreadId,
        item_id: &TurnItemId,
        run_id: Option<&RunId>,
        run_ordinal: Option<u64>,
        placement: ItemPlacement,
    ) -> Result<u64, Error> {
        place(
            self.conn,
            &Place {
                thread_id: thread_id.as_str(),
                item_id: item_id.as_str(),
                run_id: run_id.map(RunId::as_str),
                run_ordinal,
                placement,
                keep_existing: false,
                move_to_end: false,
            },
        )
    }
}
