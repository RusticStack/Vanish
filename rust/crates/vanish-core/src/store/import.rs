//! A finished chat from another program, written in one transaction, and brought up to date by a
//! later import as long as no turn has run here.

use vanish_contracts::{
    ApplicationProjectCreatedEvent, ApplicationProjectCreatedPayload, ApplicationProjectEvent,
    DateTimeUtc, EventId, OrchestrationV2AppThread, OrchestrationV2DomainEventThreadArchivedType,
    ThreadId,
};
use vanish_db::rusqlite::{Connection, params};

use super::{Tx, commit, load, project, reads, rows};
use crate::model::{Error, EventBody, EventMeta, Imported, ImportedThread, ProjectRecord, Records};

fn invalid(error: impl std::fmt::Display) -> Error {
    Error::StoredRecord {
        table: "import",
        cause: error.to_string(),
    }
}

/// Removes the history an earlier import wrote; the new one replaces it.
fn clear_history(conn: &Connection, thread_id: &ThreadId) -> Result<(), Error> {
    for sql in [
        // The search index is keyed by message rows, which new messages can take over.
        rows::UNINDEX[0],
        rows::UNINDEX[1],
        "DELETE FROM runs WHERE thread_id = ?1",
        "DELETE FROM items WHERE thread_id = ?1",
        "DELETE FROM positions WHERE thread_id = ?1",
        "DELETE FROM messages WHERE thread_id = ?1",
        "DELETE FROM records WHERE thread_id = ?1",
    ] {
        rows::execute(conn, sql, [thread_id.as_str()])?;
    }
    Ok(())
}

macro_rules! item_thread {
    ($item:expr, $thread:expr) => {{
        use vanish_contracts::OrchestrationV2TurnItem as Item;
        match $item {
            Item::Notification(item) => item.thread_id = $thread,
            Item::UserMessage(item) => item.thread_id = $thread,
            Item::AssistantMessage(item) => item.thread_id = $thread,
            Item::Reasoning(item) => item.thread_id = $thread,
            Item::ProposedPlan(item) => item.thread_id = $thread,
            Item::TodoList(item) => item.thread_id = $thread,
            Item::UserInputRequest(item) => item.thread_id = $thread,
            Item::FileChange(item) => item.thread_id = $thread,
            Item::CommandExecution(item) => item.thread_id = $thread,
            Item::FileSearch(item) => item.thread_id = $thread,
            Item::WebSearch(item) => item.thread_id = $thread,
            Item::ApprovalRequest(item) => item.thread_id = $thread,
            Item::Checkpoint(item) => item.thread_id = $thread,
            Item::RunInterruptRequest(item) => item.thread_id = $thread,
            Item::RunInterruptResult(item) => item.thread_id = $thread,
            Item::SystemNotice(item) => item.thread_id = $thread,
            Item::Error(item) => item.thread_id = $thread,
            Item::Compaction(item) => item.thread_id = $thread,
            Item::Handoff(item) => item.thread_id = $thread,
            Item::Fork(item) => item.thread_id = $thread,
            Item::ThreadCreated(item) => item.thread_id = $thread,
            Item::SecretRequest(item) => item.thread_id = $thread,
            Item::LinkRequest(item) => item.thread_id = $thread,
            Item::HandoffRequest(item) => item.thread_id = $thread,
            Item::Subagent(item) => item.thread_id = $thread,
            Item::DynamicTool(item) => item.thread_id = $thread,
        }
    }};
}

/// Moves the records of an imported chat onto the thread it was imported to before.
fn retarget(records: &mut Records, thread_id: &ThreadId) {
    for thread in &mut records.threads {
        if thread.lineage.root_thread_id == thread.id {
            thread.lineage.root_thread_id = thread_id.clone();
        }
        thread.id = thread_id.clone();
    }
    for run in &mut records.runs {
        run.thread_id = thread_id.clone();
    }
    for node in &mut records.nodes {
        node.thread_id = thread_id.clone();
    }
    for message in &mut records.messages {
        message.thread_id = thread_id.clone();
    }
    for item in &mut records.turn_items {
        item_thread!(item, thread_id.clone());
    }
    for provider_thread in &mut records.provider_threads {
        provider_thread.app_thread_id = Some(thread_id.clone());
    }
    for position in &mut records.turn_item_positions {
        position.thread_id = thread_id.clone();
    }
}

/// What the importer now says, over what is stored: what the user changed since the last import
/// stays.
fn refreshed(
    stored: &OrchestrationV2AppThread,
    before: &OrchestrationV2AppThread,
    next: &OrchestrationV2AppThread,
) -> OrchestrationV2AppThread {
    let mut thread = stored.clone();
    thread.updated_at = next.updated_at;
    thread.active_provider_thread_id = next.active_provider_thread_id.clone();
    if stored.title == before.title {
        thread.title.clone_from(&next.title);
    }
    if stored.archived_at == before.archived_at {
        thread.archived_at = next.archived_at;
    }
    if stored.pinned_at == before.pinned_at {
        thread.pinned_at = next.pinned_at;
    }
    if stored.model_selection == before.model_selection
        && stored.provider_instance_id == before.provider_instance_id
    {
        thread.model_selection.clone_from(&next.model_selection);
        thread.provider_instance_id = next.provider_instance_id.clone();
    }
    thread
}

fn project_created(
    record: &ProjectRecord,
    now: DateTimeUtc,
) -> Result<ApplicationProjectEvent, Error> {
    let event_id = EventId::new(format!(
        "event:import:{}:{}",
        record.project_id.as_str(),
        now.epoch_millis()
    ))
    .map_err(invalid)?;
    Ok(ApplicationProjectEvent::ProjectCreated(Box::new(
        ApplicationProjectCreatedEvent {
            sequence: 0,
            event_id,
            aggregate_kind: Default::default(),
            aggregate_id: record.project_id.clone(),
            occurred_at: now.to_string(),
            command_id: None,
            causation_event_id: None,
            correlation_id: None,
            metadata: Default::default(),
            r#type: Default::default(),
            payload: ApplicationProjectCreatedPayload {
                project_id: record.project_id.clone(),
                title: record.title.clone(),
                workspace_root: record.workspace_root.clone(),
                repository_identity: None,
                default_model_selection: record.default_model_selection.clone(),
                default_thread_env_mode: Some(record.default_thread_env_mode),
                favicon_path: Some(record.favicon_path.clone()),
                project_icon: Some(record.project_icon.clone()),
                scripts: record.scripts.clone(),
                tracked_folders: Some(record.tracked_folders.clone()),
                created_at: record.created_at.to_string(),
                updated_at: record.updated_at.to_string(),
            },
        },
    )))
}

impl Tx<'_> {
    /// Writes or updates a finished thread from another program, matched by its origin or by
    /// the native session id of a thread started here. A thread that has run here since keeps
    /// what it has.
    pub fn import_thread(
        &mut self,
        imported: ImportedThread,
        now: DateTimeUtc,
    ) -> Result<Imported, Error> {
        let existing = reads::imported_chat(self.conn, &imported.origin)?;
        if let Some(chat) = existing.as_ref().filter(|chat| chat.ran_here) {
            return Ok(Imported {
                thread_id: chat.thread_id.clone(),
                created: false,
            });
        }
        let mut records = imported.records;
        let [given] = records.threads.as_slice() else {
            return Err(invalid("an imported chat is one thread"));
        };
        let thread_id = existing
            .as_ref()
            .map_or_else(|| given.id.clone(), |chat| chat.thread_id.clone());
        retarget(&mut records, &thread_id);

        let mut added = Vec::new();
        for record in std::mem::take(&mut records.projects) {
            if reads::project(self.conn, &record.project_id)?.is_none() {
                added.push(record);
            }
        }
        for record in &added {
            rows::project(self.conn, record)?;
            let event = project::append(self.conn, project_created(record, now)?)?;
            self.signals.publication.project_events.push(event);
        }

        let given = records.threads.remove(0);
        let thread = match &existing {
            Some(_) => {
                let before: OrchestrationV2AppThread = rows::decode(
                    "thread",
                    &rows::text(
                        self.conn,
                        "SELECT origin_import FROM threads WHERE id = ?1",
                        [thread_id.as_str()],
                    )?
                    .unwrap_or_default(),
                )?;
                let stored = reads::thread(self.conn, &thread_id)?
                    .ok_or_else(|| invalid("the imported thread is gone"))?;
                clear_history(self.conn, &thread_id)?;
                refreshed(&stored, &before, &given)
            }
            None => given.clone(),
        };
        rows::thread(self.conn, &thread)?;
        load::records(self.conn, &records)?;
        rows::execute(
            self.conn,
            "UPDATE threads SET origin = ?2, origin_fork = ?3, origin_import = ?4, ran_here = 0
             WHERE id = ?1",
            params![
                thread_id.as_str(),
                reads::origin_key(&imported.origin),
                imported.fork,
                rows::encode("thread", &given)?,
            ],
        )?;

        // The event tells open clients; the rows are already written.
        let event_id = EventId::new(format!(
            "event:import:{}:{}",
            thread_id.as_str(),
            now.epoch_millis()
        ))
        .map_err(invalid)?;
        let body = match existing {
            Some(_) => EventBody::Thread(
                OrchestrationV2DomainEventThreadArchivedType::ThreadMetadataUpdated,
                Box::new(thread),
            ),
            None => EventBody::ThreadCreated(Box::new(thread)),
        };
        let event = EventMeta::new(event_id, thread_id.clone(), now).event(body);
        let stored = commit::append(self.conn, None, vec![event])?;
        self.record(stored, now)?;
        crate::read::rebuild_derived(self.conn, std::slice::from_ref(&thread_id), now)?;
        Ok(Imported {
            thread_id,
            created: existing.is_none(),
        })
    }

    /// The first turn opened a copy of the imported session: later turns resume the copy.
    pub fn import_forked(&mut self, thread_id: &ThreadId) -> Result<(), Error> {
        rows::execute(
            self.conn,
            "UPDATE threads SET origin_fork = 0 WHERE id = ?1",
            [thread_id.as_str()],
        )?;
        Ok(())
    }
}
