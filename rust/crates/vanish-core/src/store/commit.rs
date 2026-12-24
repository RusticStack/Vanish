//! The transactions of commands and of everything else that writes events (`EventSink.ts`).

use vanish_contracts::{ApplicationProjectEvent, CommandId, DateTimeUtc, ThreadId};
use vanish_db::rusqlite::{Connection, params};

use super::{Tx, apply, project, reads, rows};
use crate::model::{
    CommandReceipt, Commit, Committed, DomainEvent, EffectLane, Error, EventExt as _, Guard,
    ProjectCommit, ReceiptStatus, Rejection, StoredEvent, Write,
};

const FORK_MISSING: &str = "Cannot fork a missing or deleted thread.";
const MERGE_BACK_MISSING: &str = "Cannot merge back from a missing or deleted thread.";

/// False when the command id is taken.
fn insert_receipt(conn: &Connection, receipt: &CommandReceipt) -> Result<bool, Error> {
    let inserted = rows::execute(
        conn,
        "INSERT INTO receipts (command_id, thread_id, project_id, type, accepted_at, result_seq,
           status, error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT (command_id) DO NOTHING",
        params![
            receipt.command_id.as_str(),
            receipt.thread_id.as_ref().map(|id| id.as_str()),
            receipt.project_id.as_ref().map(|id| id.as_str()),
            receipt.command_type,
            receipt.accepted_at.epoch_millis(),
            rows::int(receipt.result_sequence),
            match receipt.status {
                ReceiptStatus::Accepted => "accepted",
                ReceiptStatus::Rejected => "rejected",
            },
            receipt.error,
        ],
    )?;
    Ok(inserted > 0)
}

fn taken(command_id: &CommandId, by: &str) -> Error {
    Error::EventSinkWrite {
        event_count: 0,
        command_id: Some(command_id.clone()),
        cause: format!("Command {command_id} was already used by a {by} command."),
    }
}

/// Stores events and returns them with their sequences.
pub(super) fn append(
    conn: &Connection,
    command_id: Option<&CommandId>,
    events: Vec<DomainEvent>,
) -> Result<Vec<StoredEvent>, Error> {
    let mut statement = conn.prepare_cached(
        "INSERT INTO events (thread_id, type, command_id, at, body) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    events
        .into_iter()
        .map(|event| {
            let sequence = statement.insert(params![
                event.event_thread_id().as_str(),
                event.event_type(),
                command_id.map(|id| id.as_str()),
                event.occurred_at().epoch_millis(),
                rows::encode("event", &event)?,
            ])?;
            Ok(StoredEvent {
                sequence: u64::try_from(sequence).unwrap_or(0),
                command_id: command_id.cloned(),
                event,
            })
        })
        .collect()
}

/// The command's source thread is gone, unless a live fork still shows the run being forked.
fn missing_source(
    conn: &Connection,
    command_type: &str,
    events: &[DomainEvent],
) -> Result<Option<&'static str>, Error> {
    for event in events {
        let (source, run_id, message) = match event {
            DomainEvent::ThreadCreated(event) if command_type == "thread.fork" => {
                match &event.payload.forked_from {
                    Some(vanish_contracts::OrchestrationV2AppThreadForkedFrom::Run(from)) => {
                        (&from.thread_id, Some(&from.run_id), FORK_MISSING)
                    }
                    _ => continue,
                }
            }
            DomainEvent::ContextTransferCreated(event)
                if command_type == "thread.merge_back"
                    && event.payload.r#type
                        == vanish_contracts::OrchestrationV2ContextTransferType::MergeBack =>
            {
                (&event.payload.source_thread_id, None, MERGE_BACK_MISSING)
            }
            _ => continue,
        };
        let live = reads::thread(conn, source)?.is_some_and(|thread| thread.deleted_at.is_none());
        if live {
            continue;
        }
        let shown = match run_id {
            Some(run_id) => reads::run_shown_by_live_fork(conn, source, run_id)?,
            None => false,
        };
        if !shown {
            return Ok(Some(message));
        }
    }
    Ok(None)
}

fn holds(conn: &Connection, guard: Guard) -> Result<bool, Error> {
    Ok(match guard {
        Guard::RunCurrent {
            thread_id,
            run_id,
            active_attempt_id,
            expected_status,
            unless_interrupt_requested,
        } => {
            let current = reads::run(conn, &run_id)?.is_some_and(|run| {
                run.thread_id == thread_id
                    && run.status == expected_status
                    && run.active_attempt_id.as_ref() == Some(&active_attempt_id)
            });
            if !current {
                return Ok(false);
            }
            match unless_interrupt_requested {
                Some((request_id, result_id)) => {
                    let stored = |id: &vanish_contracts::TurnItemId| -> Result<bool, Error> {
                        Ok(conn
                            .prepare_cached(
                                "SELECT EXISTS (SELECT 1 FROM items
                                   WHERE id = ?1 AND thread_id = ?2)",
                            )?
                            .query_row([id.as_str(), thread_id.as_str()], |row| row.get(0))?)
                    };
                    !(stored(&request_id)? && !stored(&result_id)?)
                }
                None => true,
            }
        }
        Guard::ProviderThreadOwner {
            provider_thread_id,
            run_id,
            active_attempt_id,
            expected_last_run_ordinal,
        } => {
            let Some(provider_thread) = reads::provider_thread(conn, &provider_thread_id)? else {
                return Ok(false);
            };
            let run = reads::run(conn, &run_id)?;
            provider_thread.last_run_ordinal == Some(expected_last_run_ordinal)
                && run.is_some_and(|run| {
                    provider_thread.app_thread_id.as_ref() == Some(&run.thread_id)
                        && run.active_attempt_id.as_ref() == Some(&active_attempt_id)
                })
        }
        Guard::ProviderThreadUnchanged(expected) => {
            reads::provider_thread(conn, &expected.id)?.as_ref() == Some(&*expected)
        }
        Guard::TurnItemUnchanged(expected) => {
            let id = rows::item_columns(&expected).id.to_owned();
            let stored = rows::text(conn, "SELECT body FROM items WHERE id = ?1", [id])?;
            stored == Some(rows::encode("turn item", &*expected)?)
        }
        Guard::SubagentUnchanged(expected) => {
            reads::subagent(conn, &expected.id)?.as_ref() == Some(&*expected)
        }
        Guard::NativeThreadUnowned {
            driver,
            provider_instance_id,
            app_thread_id,
            native_thread_ref,
        } => {
            let Some(native_id) = native_thread_ref.and_then(|native| native.native_id) else {
                return Ok(true);
            };
            let owned: bool = conn
                .prepare_cached(
                    "SELECT EXISTS (SELECT 1 FROM records
                       WHERE native_id = ?1 AND kind = 'provider_thread' AND thread_id IS NOT ?2
                         AND json_extract(body, '$.driver') = ?3
                         AND json_extract(body, '$.providerInstanceId') = ?4)",
                )?
                .query_row(
                    [
                        native_id.as_str(),
                        app_thread_id.as_ref().map_or("", |id| id.as_str()),
                        driver.as_str(),
                        provider_instance_id.as_str(),
                    ],
                    |row| row.get(0),
                )?;
            !owned
        }
        Guard::Holds(condition) => condition(conn)?,
    })
}

impl Tx<'_> {
    /// Writes the rows of stored events and what is derived from them, and publishes them.
    pub(super) fn record(
        &mut self,
        stored: Vec<StoredEvent>,
        now: DateTimeUtc,
    ) -> Result<(), Error> {
        let counts = apply::apply(self.conn, &stored)?;
        crate::read::apply_derived(self.conn, &stored, &counts, now)?;
        if crate::streams::attention::record(self.conn, &stored, now)? {
            self.signals.publication.attention = true;
        }
        // A turn start can wait for a run of another thread to leave `starting`.
        if stored.iter().any(|stored| {
            matches!(
                stored.event,
                DomainEvent::RunCreated(_) | DomainEvent::RunUpdated(_)
            )
        }) {
            self.wake(EffectLane::Turns);
        }
        self.signals.publication.events.extend(stored);
        Ok(())
    }

    /// `commitCommand`: receipt, events with their positions, rows, cancellations and outbox.
    /// Calls [`crate::read::apply_derived`] and [`crate::streams::attention::record`].
    pub fn commit(&mut self, commit: Commit) -> Result<Committed, Error> {
        let Commit {
            command_id,
            thread_id,
            command_type,
            accepted_at,
            plan,
        } = commit;
        if let Some(existing) = reads::receipt(self.conn, &command_id)? {
            if existing.project_id.is_some() {
                return Err(taken(&command_id, "project"));
            }
            return Ok(Committed {
                receipt: existing,
                events: reads::events_by_command(self.conn, &command_id)?,
                committed: false,
                cancelled_effects: Vec::new(),
            });
        }
        let mut receipt = CommandReceipt {
            command_id: command_id.clone(),
            thread_id: Some(thread_id.clone()),
            project_id: None,
            command_type,
            accepted_at,
            result_sequence: 0,
            status: ReceiptStatus::Accepted,
            error: None,
        };
        // Maintenance can purge a deleted source after the command was decided.
        if let Some(message) = missing_source(self.conn, &receipt.command_type, &plan.events)? {
            receipt.result_sequence = reads::latest_sequence(self.conn, Some(&thread_id))?;
            receipt.status = ReceiptStatus::Rejected;
            receipt.error = Some(message.to_owned());
            insert_receipt(self.conn, &receipt)?;
            return Ok(Committed {
                receipt,
                events: Vec::new(),
                committed: false,
                cancelled_effects: Vec::new(),
            });
        }
        let mut events = plan.events;
        if let Some(run_id) = &plan.delegated_completion_only_run_id {
            apply::delegated_completion_only(self.conn, &mut events, Some(run_id))?;
        }
        apply::normalize(self.conn, &mut events, None, None, false)?;
        let stored = append(self.conn, Some(&command_id), events)?;
        receipt.result_sequence = match stored.last() {
            Some(last) => last.sequence,
            // A Stop that changes nothing can still queue the stop of its delegated tasks.
            None if !plan.effects.is_empty() => {
                reads::latest_sequence(self.conn, Some(&thread_id))?
            }
            None => {
                return Err(Error::EventSinkWrite {
                    event_count: 0,
                    cause: format!("Command {command_id} produced no orchestration events."),
                    command_id: Some(command_id),
                });
            }
        };
        self.record(stored.clone(), accepted_at)?;
        let cancelled_effects = match &plan.cancel_effects {
            Some(cancellation) => self.cancel_unsettled(&thread_id, cancellation, accepted_at)?,
            None => Vec::new(),
        };
        self.enqueue(&plan.effects, accepted_at)?;
        insert_receipt(self.conn, &receipt)?;
        Ok(Committed {
            receipt,
            events: stored,
            committed: true,
            cancelled_effects,
        })
    }

    /// `commitRejectedCommand`. Returns the stored receipt when the command id is taken.
    pub fn reject(&mut self, rejection: Rejection) -> Result<CommandReceipt, Error> {
        let receipt = CommandReceipt {
            result_sequence: reads::latest_sequence(self.conn, Some(&rejection.thread_id))?,
            command_id: rejection.command_id,
            thread_id: Some(rejection.thread_id),
            project_id: None,
            command_type: rejection.command_type,
            accepted_at: rejection.rejected_at,
            status: ReceiptStatus::Rejected,
            error: Some(rejection.error),
        };
        if insert_receipt(self.conn, &receipt)? {
            return Ok(receipt);
        }
        let existing = reads::receipt(self.conn, &receipt.command_id)?;
        Ok(existing
            .filter(|existing| existing.project_id.is_none())
            .unwrap_or(receipt))
    }

    /// Accepts a command that changes nothing: only its receipt, with the thread's newest
    /// sequence. False with the stored receipt when the command id is taken.
    pub fn accept_unchanged(
        &mut self,
        command_id: &CommandId,
        thread_id: &ThreadId,
        command_type: &str,
        now: DateTimeUtc,
    ) -> Result<(CommandReceipt, bool), Error> {
        let receipt = CommandReceipt {
            command_id: command_id.clone(),
            thread_id: Some(thread_id.clone()),
            project_id: None,
            command_type: command_type.to_owned(),
            accepted_at: now,
            result_sequence: reads::latest_sequence(self.conn, Some(thread_id))?,
            status: ReceiptStatus::Accepted,
            error: None,
        };
        if insert_receipt(self.conn, &receipt)? {
            return Ok((receipt, true));
        }
        match reads::receipt(self.conn, command_id)? {
            Some(existing) if existing.project_id.is_none() => Ok((existing, false)),
            _ => Err(taken(command_id, "project")),
        }
    }

    fn existing_project_receipt(&self, command_id: &CommandId) -> Result<CommandReceipt, Error> {
        match reads::receipt(self.conn, command_id)? {
            Some(existing) if existing.project_id.is_some() => Ok(existing),
            _ => Err(taken(command_id, "thread")),
        }
    }

    /// `commitProjectCommand`. False with the stored receipt when the command id is taken.
    pub fn commit_project(
        &mut self,
        commit: ProjectCommit,
    ) -> Result<(CommandReceipt, bool), Error> {
        let mut receipt = CommandReceipt {
            command_id: commit.command_id,
            thread_id: None,
            project_id: Some(commit.project_id),
            command_type: commit.command_type,
            accepted_at: commit.accepted_at,
            result_sequence: 0,
            status: ReceiptStatus::Accepted,
            error: None,
        };
        if !insert_receipt(self.conn, &receipt)? {
            return Ok((self.existing_project_receipt(&receipt.command_id)?, false));
        }
        let event: ApplicationProjectEvent = project::append(self.conn, commit.event)?;
        project::apply(self.conn, &event)?;
        receipt.result_sequence = project::sequence(&event);
        rows::execute(
            self.conn,
            "UPDATE receipts SET result_seq = ?2 WHERE command_id = ?1",
            params![
                receipt.command_id.as_str(),
                rows::int(receipt.result_sequence)
            ],
        )?;
        self.signals.publication.project_events.push(event);
        Ok((receipt, true))
    }

    /// `commitRejectedProjectCommand`; the rejection's `thread_id` is the project's id.
    pub fn reject_project(&mut self, rejection: Rejection) -> Result<CommandReceipt, Error> {
        let project_id = vanish_contracts::ProjectId::new(rejection.thread_id.as_str().to_owned())
            .map_err(|error| Error::StoredRecord {
                table: "receipt",
                cause: error.to_string(),
            })?;
        let receipt = CommandReceipt {
            command_id: rejection.command_id,
            thread_id: None,
            project_id: Some(project_id),
            command_type: rejection.command_type,
            accepted_at: rejection.rejected_at,
            result_sequence: reads::latest_sequence(self.conn, None)?,
            status: ReceiptStatus::Rejected,
            error: Some(rejection.error),
        };
        if insert_receipt(self.conn, &receipt)? {
            return Ok(receipt);
        }
        self.existing_project_receipt(&receipt.command_id)
    }

    /// `write`, `writeWithEffects` and the `writeIf*` family. `None` when a guard does not
    /// hold, and then nothing is written.
    pub fn write(&mut self, write: Write) -> Result<Option<Vec<StoredEvent>>, Error> {
        for guard in write.guards {
            if !holds(self.conn, guard)? {
                return Ok(None);
            }
        }
        let mut events = write.events;
        if write.skip_unchanged_node
            && let [DomainEvent::NodeUpdated(event)] = events.as_slice()
        {
            let stored = rows::text(
                self.conn,
                "SELECT body FROM records WHERE id = ?1 AND kind = 'node'",
                [event.payload.id.as_str()],
            )?;
            if stored == Some(rows::encode("node", &event.payload)?) {
                return Ok(Some(Vec::new()));
            }
        }
        if write.delegated_completion_only {
            apply::delegated_completion_only(self.conn, &mut events, None)?;
        }
        if write.guard_pending_request_cancellations {
            apply::guard_request_cancellations(self.conn, &mut events)?;
        }
        apply::normalize(
            self.conn,
            &mut events,
            write.move_turn_item_to_end.as_ref(),
            write.run_start_item.as_ref(),
            write.keep_stored_context_usage,
        )?;
        let stored = append(self.conn, write.command_id.as_ref(), events)?;
        let now = match write
            .now
            .or_else(|| stored.iter().map(|stored| stored.event.occurred_at()).max())
        {
            Some(now) => now,
            // Better the last time anything happened than the start of the epoch.
            None => rows::time(
                self.conn
                    .prepare_cached(
                        "SELECT COALESCE((SELECT at FROM events ORDER BY seq DESC LIMIT 1), 0)",
                    )?
                    .query_row([], |row| row.get(0))?,
            )?,
        };
        let thread_id = write.thread_id.or_else(|| {
            let first = stored.first().map(|stored| &stored.event);
            first
                .map(|event| event.event_thread_id().clone())
                .or_else(|| write.effects.first().map(|effect| effect.thread_id.clone()))
        });
        if write.restart_reconcile {
            self.signals.publication.restart_reconcile = true;
        }
        self.record(stored.clone(), now)?;
        if let (Some(cancellation), Some(thread_id)) = (&write.cancel_effects, &thread_id) {
            self.cancel_unsettled(thread_id, cancellation, now)?;
        }
        self.enqueue(&write.effects, now)?;
        Ok(Some(stored))
    }
}
