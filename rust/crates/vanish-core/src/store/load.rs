//! Writing records as they are, without events: recorded state in tests, and imports.

use std::collections::BTreeSet;

use vanish_contracts::{DateTimeUtc, ThreadId};
use vanish_db::rusqlite::{Connection, params};

use super::{outbox, rows};
use crate::model::{Error, Records};

/// Writes every record, then returns the threads that were written to.
pub(super) fn records(conn: &Connection, records: &Records) -> Result<Vec<ThreadId>, Error> {
    let mut threads = BTreeSet::new();
    for project in &records.projects {
        rows::project(conn, project)?;
    }
    for thread in &records.threads {
        rows::thread(conn, thread)?;
        threads.insert(thread.id.clone());
    }
    for run in &records.runs {
        rows::run(conn, run)?;
        threads.insert(run.thread_id.clone());
    }
    // Attempts, turns and requests name no thread themselves.
    for attempt in &records.run_attempts {
        let thread_id = thread_of(
            conn,
            "SELECT thread_id FROM runs WHERE id = ?1",
            &attempt.run_id,
        )?;
        rows::attempt(conn, &thread_id, attempt)?;
    }
    for node in &records.nodes {
        rows::node(conn, node)?;
        threads.insert(node.thread_id.clone());
    }
    for task in &records.subagents {
        rows::subagent(conn, task)?;
        threads.insert(task.thread_id.clone());
    }
    for session in &records.provider_sessions {
        rows::provider_session(conn, None, session)?;
    }
    for binding in &records.session_bindings {
        rows::bind_session(
            conn,
            binding.provider_session_id.as_str(),
            binding.thread_id.as_str(),
        )?;
        threads.insert(binding.thread_id.clone());
    }
    for provider_thread in &records.provider_threads {
        rows::provider_thread(conn, provider_thread)?;
        threads.extend(provider_thread.app_thread_id.clone());
    }
    for turn in &records.provider_turns {
        let mut thread_id = thread_of(
            conn,
            "SELECT thread_id FROM records WHERE id = ?1 AND kind = 'node'",
            &turn.node_id,
        )?;
        if let (true, Some(attempt_id)) = (thread_id.is_empty(), &turn.run_attempt_id) {
            thread_id = thread_of(
                conn,
                "SELECT thread_id FROM records WHERE id = ?1 AND kind = 'attempt'",
                attempt_id,
            )?;
        }
        rows::provider_turn(conn, &thread_id, turn)?;
    }
    for request in &records.runtime_requests {
        let mut thread_id = thread_of(
            conn,
            "SELECT thread_id FROM records WHERE id = ?1 AND kind = 'node'",
            &request.node_id,
        )?;
        if let (true, Some(turn_id)) = (thread_id.is_empty(), &request.provider_turn_id) {
            thread_id = thread_of(
                conn,
                "SELECT thread_id FROM records WHERE id = ?1 AND kind = 'provider_turn'",
                turn_id,
            )?;
        }
        rows::runtime_request(conn, &thread_id, request)?;
    }
    for message in &records.messages {
        rows::message(conn, message)?;
        threads.insert(message.thread_id.clone());
    }
    for plan in &records.plans {
        rows::plan(conn, plan)?;
    }
    for item in &records.turn_items {
        rows::turn_item(conn, item)?;
    }
    for position in &records.turn_item_positions {
        rows::execute(
            conn,
            "INSERT OR REPLACE INTO positions (thread_id, item_id, ordinal)
             SELECT ?1, ?2, ?3 WHERE NOT EXISTS (SELECT 1 FROM items WHERE id = ?2)",
            params![
                position.thread_id.as_str(),
                position.turn_item_id.as_str(),
                rows::int(position.ordinal)
            ],
        )?;
    }
    for scope in &records.checkpoint_scopes {
        rows::checkpoint_scope(conn, scope)?;
    }
    for checkpoint in &records.checkpoints {
        rows::checkpoint(conn, checkpoint)?;
    }
    for handoff in &records.context_handoffs {
        rows::context_handoff(conn, handoff)?;
    }
    for transfer in &records.context_transfers {
        rows::context_transfer(conn, transfer)?;
    }
    for effect in &records.effects {
        outbox::insert(conn, effect)?;
    }
    Ok(threads.into_iter().collect())
}

/// The newest time any of these threads changed: the clock a load without one goes by.
pub(super) fn newest(records: &Records) -> DateTimeUtc {
    records
        .threads
        .iter()
        .map(|thread| thread.updated_at)
        .max_by_key(|at| at.epoch_millis())
        .unwrap_or_default()
}

fn thread_of(
    conn: &Connection,
    sql: &str,
    id: &impl std::borrow::Borrow<str>,
) -> Result<String, Error> {
    Ok(rows::text(conn, sql, [id.borrow()])?.unwrap_or_default())
}
