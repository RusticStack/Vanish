//! `orchestration.subscribeShell`: the list of threads and projects, then what changes in it.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher as _};
use std::sync::Arc;
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;
use vanish_contracts::{
    OrchestrationV2DomainEvent as DomainEvent, OrchestrationV2SubscribeShellInput as Input,
    ProjectId, ThreadId,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _};
use vanish_rpc::Json;

use super::feed::{Feed, Outlet, Stop, raw};
use super::thread::pruned_through;
use crate::model::{Error, EventExt as _, Publication, StoredEvent};
use crate::read::{Identities, ShellText, snapshot};
use crate::store::{Store, reads};

/// Changes are gathered this long, or until there are this many.
const WINDOW: Duration = Duration::from_millis(50);
const BATCH: usize = 512;
/// A resume over more events than this needs the changed rows to be few.
const MAX_GAP: u64 = 1000;
const MAX_REPLAY_BYTES: i64 = 8 * 1024 * 1024;
const MAX_CHANGED: usize = 50;
/// How soon an unchanged row may be told again, so that a resume cursor does not stay behind.
pub(super) const UNCHANGED_RESEND: Duration = Duration::from_secs(5);
/// A patch of more fields than this is sent as the whole row.
const MAX_PATCH_FIELDS: usize = 12;
/// Rows a subscriber is remembered to hold.
const MAX_TRACKED: usize = 2048;

/// One thing a commit changed.
#[derive(Debug, Clone)]
enum Entry {
    Thread {
        seq: u64,
        id: ThreadId,
        /// A client waits to hear of this command even if nothing changed.
        acknowledges: bool,
        /// Only says something about the transcript, which a subagent's row does not show.
        transcript: bool,
        /// Set by the event that makes the thread.
        created_subagent: Option<bool>,
    },
    Project {
        seq: u64,
        id: ProjectId,
    },
}

fn acknowledged(kind: &str) -> bool {
    matches!(
        kind,
        "thread.settled"
            | "thread.unsettled"
            | "thread.snoozed"
            | "thread.unsnoozed"
            | "thread.auto-settle-set"
            | "thread.pinned"
            | "thread.unpinned"
            | "thread.pin-reordered"
            | "thread.active-reordered"
            | "thread.model-selection-updated"
            | "thread.provider-switched"
    )
}

fn transcript(event: &DomainEvent) -> bool {
    use vanish_contracts::OrchestrationV2TurnItem as Item;
    match event {
        // These start or end a subagent's wait for the user, which its parent shows.
        DomainEvent::TurnItemUpdated(update) => !matches!(
            update.payload,
            Item::SecretRequest(_) | Item::UserMessage(_)
        ),
        DomainEvent::NodeUpdated(update) => {
            update.payload.kind.as_str() != "root_turn" || update.payload.run_id.is_some()
        }
        DomainEvent::ProviderTurnUpdated(_) | DomainEvent::MessageUpdated(_) => true,
        _ => false,
    }
}

fn entry(stored: &StoredEvent) -> Entry {
    let event = &stored.event;
    let created_subagent = match event {
        DomainEvent::ThreadCreated(created) => Some(
            created
                .payload
                .lineage
                .relationship_to_parent
                .as_ref()
                .is_some_and(|relation| relation.as_str() == "subagent"),
        ),
        _ => None,
    };
    Entry::Thread {
        seq: stored.sequence,
        id: event.event_thread_id().clone(),
        acknowledges: acknowledged(event.event_type()),
        transcript: transcript(event),
        created_subagent,
    }
}

fn pick(commit: &Publication, pending: &mut std::collections::VecDeque<Entry>) {
    pending.extend(commit.events.iter().map(entry));
    pending.extend(commit.project_events.iter().map(|event| Entry::Project {
        seq: crate::read::project_event_sequence(event),
        id: crate::read::project_event_project(event),
    }));
}

/// What changed, each row once, in the order of its last change.
#[derive(Debug, Default)]
struct Changed {
    threads: HashMap<ThreadId, (u64, bool)>,
    projects: HashMap<ProjectId, u64>,
}

enum Row {
    Thread {
        seq: u64,
        id: ThreadId,
        acknowledges: bool,
        /// `None` when the thread is gone or archived.
        body: Option<String>,
    },
    Project {
        seq: u64,
        id: ProjectId,
        row: Option<Value>,
    },
}

impl Row {
    fn seq(&self) -> u64 {
        match self {
            Self::Thread { seq, .. } | Self::Project { seq, .. } => *seq,
        }
    }
}

fn read_rows(
    conn: &Connection,
    changed: Changed,
    project: impl Fn(&ProjectId) -> Result<Option<Value>, Error>,
) -> Result<Vec<Row>, Error> {
    let mut rows = Vec::with_capacity(changed.threads.len() + changed.projects.len());
    let mut statement = conn.prepare_cached(
        "SELECT s.body FROM threads t JOIN shell s ON s.thread_id = t.id
         WHERE t.id = ?1 AND t.deleted_at IS NULL AND t.archived_at IS NULL",
    )?;
    for (id, (seq, acknowledges)) in changed.threads {
        let body = statement
            .query_row([id.as_str()], |row| row.get(0))
            .optional()?;
        rows.push(Row::Thread {
            seq,
            id,
            acknowledges,
            body,
        });
    }
    for (id, seq) in changed.projects {
        let row = project(&id)?;
        rows.push(Row::Project { seq, id, row });
    }
    rows.sort_by_key(Row::seq);
    Ok(rows)
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// What a subscriber holds of one row: a hash of each field, so that 2,000 rows cost little.
struct Sent {
    fields: Box<[(u64, u64)]>,
    at: Instant,
}

/// How one subscriber wants rows.
struct Wire {
    /// How soon an unchanged row may be told again.
    resend: Duration,
    compact: bool,
    deltas: bool,
    sent: IndexMap<ThreadId, Sent>,
}

impl Wire {
    fn remember(&mut self, id: ThreadId, fields: Box<[(u64, u64)]>) {
        self.sent.shift_remove(&id);
        self.sent.insert(
            id,
            Sent {
                fields,
                at: Instant::now(),
            },
        );
        if self.sent.len() > MAX_TRACKED {
            self.sent.shift_remove_index(0);
        }
    }

    fn whole(&self, seq: u64, body: &str) -> Result<String, Stop> {
        if !self.compact {
            return Ok(format!(
                r#"{{"kind":"thread.updated","sequence":{seq},"location":"active","thread":{body}}}"#
            ));
        }
        let mut row: Value = crate::read::parse_row(body)?;
        if let Some(row) = row.as_object_mut() {
            vanish_contracts::compact_shell_thread_row(row);
        }
        Ok(format!(
            r#"{{"kind":"thread.updated","sequence":{seq},"location":"active","thread":{row},"compactShell":true}}"#
        ))
    }

    /// The item that tells this subscriber about a thread's row, if any.
    fn thread(
        &mut self,
        seq: u64,
        id: ThreadId,
        acknowledges: bool,
        body: &str,
    ) -> Result<Option<String>, Stop> {
        let row: BTreeMap<&str, &RawValue> =
            serde_json::from_str(body).map_err(|error| Error::StoredRecord {
                table: "shell",
                cause: error.to_string(),
            })?;
        let fields: Box<[(u64, u64)]> = row
            .iter()
            .map(|(name, value)| (hash(name), hash(value.get())))
            .collect();
        let updated_at = hash("updatedAt");
        let Some(previous) = self.sent.get(&id) else {
            let item = self.whole(seq, body)?;
            self.remember(id, fields);
            return Ok(Some(item));
        };
        let before: HashMap<u64, u64> = previous.fields.iter().copied().collect();
        let changed: Vec<u64> = fields
            .iter()
            .filter(|(name, value)| before.get(name) != Some(value))
            .map(|(name, _)| *name)
            .collect();
        let kept = fields
            .iter()
            .filter(|(name, _)| before.contains_key(name))
            .count();
        let lost = kept < before.len();
        let unchanged = !lost && changed.iter().all(|name| *name == updated_at);
        if !acknowledges && unchanged && previous.at.elapsed() < self.resend {
            return Ok(None);
        }
        let item = if !self.deltas || lost || changed.len() > MAX_PATCH_FIELDS {
            self.whole(seq, body)?
        } else if changed.is_empty() {
            format!(r#"{{"kind":"cursor","sequence":{seq}}}"#)
        } else {
            let patch = row
                .iter()
                .filter(|(name, _)| changed.contains(&hash(name)))
                .map(|(name, value)| format!("{}:{}", json!(name), value.get()))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                r#"{{"kind":"thread.patched","sequence":{seq},"location":"active","threadId":{},"patch":{{{patch}}}}}"#,
                json!(id)
            )
        };
        self.remember(id, fields);
        Ok(Some(item))
    }

    fn items(&mut self, rows: Vec<Row>) -> Result<Vec<Json>, Stop> {
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            let item = match row {
                Row::Thread {
                    seq,
                    id,
                    acknowledges,
                    body: Some(body),
                } => self.thread(seq, id, acknowledges, &body)?,
                Row::Thread { seq, id, .. } => {
                    self.sent.shift_remove(&id);
                    Some(format!(
                        r#"{{"kind":"thread.removed","sequence":{seq},"location":"active","threadId":{}}}"#,
                        json!(id)
                    ))
                }
                Row::Project {
                    seq,
                    row: Some(mut project),
                    ..
                } => {
                    if self.compact
                        && let Some(project) = project.as_object_mut()
                    {
                        vanish_contracts::compact_shell_project_row(project);
                    }
                    let flag = if self.compact {
                        r#","compactShell":true"#
                    } else {
                        ""
                    };
                    Some(format!(
                        r#"{{"kind":"project.updated","sequence":{seq},"project":{project}{flag}}}"#
                    ))
                }
                Row::Project { seq, id, .. } => Some(format!(
                    r#"{{"kind":"project.removed","sequence":{seq},"projectId":{}}}"#,
                    json!(id)
                )),
            };
            if let Some(item) = item {
                items.push(raw(item)?);
            }
        }
        Ok(items)
    }
}

/// Which threads are subagents, as far as this subscriber had to know.
#[derive(Default)]
struct Subagents(HashMap<ThreadId, bool>);

/// Coalesces entries, dropping the transcript updates of subagents.
fn gather(
    conn: &Connection,
    entries: &[Entry],
    subagents: &mut Subagents,
) -> Result<Changed, Error> {
    let mut changed = Changed::default();
    for entry in entries {
        match entry {
            Entry::Thread {
                seq,
                id,
                acknowledges,
                transcript,
                created_subagent,
            } => {
                if let Some(subagent) = created_subagent {
                    subagents.0.insert(id.clone(), *subagent);
                }
                if *transcript {
                    let subagent = match subagents.0.get(id) {
                        Some(known) => *known,
                        None => {
                            let found = reads::thread(conn, id)?.is_some_and(|thread| {
                                thread
                                    .lineage
                                    .relationship_to_parent
                                    .as_ref()
                                    .is_some_and(|relation| relation.as_str() == "subagent")
                            });
                            subagents.0.insert(id.clone(), found);
                            found
                        }
                    };
                    if subagent {
                        continue;
                    }
                }
                let row = changed.threads.entry(id.clone()).or_default();
                *row = (row.0.max(*seq), row.1 || *acknowledges);
            }
            Entry::Project { seq, id } => {
                let row = changed.projects.entry(id.clone()).or_default();
                *row = (*row).max(*seq);
            }
        }
    }
    Ok(changed)
}

/// What a resume from `after` can send instead of a snapshot.
fn missed(conn: &Connection, after: u64, head: u64) -> Result<Option<Vec<Entry>>, Error> {
    if after == head {
        return Ok(Some(Vec::new()));
    }
    if after > head || after < pruned_through(conn)? {
        return Ok(None);
    }
    let gap = head - after;
    let after = i64::try_from(after).unwrap_or(i64::MAX);
    let head = i64::try_from(head).unwrap_or(i64::MAX);
    let replayable = gap <= MAX_GAP
        && {
            let bytes: i64 = conn
            .prepare_cached(
                "SELECT coalesce(sum(octet_length(body)), 0) FROM events WHERE seq > ?1 AND seq <= ?2",
            )?
            .query_row((after, head), |row| row.get(0))?;
            bytes <= MAX_REPLAY_BYTES
        };
    let mut entries = Vec::new();
    if !replayable {
        // Too much to read back: one row per changed thread or project still catches up if there
        // are few of them.
        let mut statement = conn.prepare_cached(
            "SELECT thread_id, project_id, max(seq),
               max(type IN ('thread.settled', 'thread.unsettled', 'thread.snoozed',
                 'thread.unsnoozed', 'thread.auto-settle-set', 'thread.pinned', 'thread.unpinned',
                 'thread.pin-reordered', 'thread.active-reordered',
                 'thread.model-selection-updated', 'thread.provider-switched'))
             FROM events WHERE seq > ?1 AND seq <= ?2 GROUP BY thread_id, project_id LIMIT 51",
        )?;
        let mut rows = statement.query((after, head))?;
        while let Some(row) = rows.next()? {
            let seq = u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0);
            entries.extend(logged(row.get(0)?, row.get(1)?, seq, row.get(3)?, false));
        }
        return Ok((entries.len() <= MAX_CHANGED).then_some(entries));
    }
    let mut statement = conn.prepare_cached(
        "SELECT thread_id, project_id, seq, type, body FROM events
         WHERE seq > ?1 AND seq <= ?2 ORDER BY seq",
    )?;
    let mut rows = statement.query((after, head))?;
    while let Some(row) = rows.next()? {
        let seq = u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0);
        let kind: String = row.get(3)?;
        let is_transcript = match kind.as_str() {
            "provider-turn.updated" | "message.updated" => true,
            "turn-item.updated" | "node.updated" => {
                let body: String = row.get(4)?;
                transcript(&crate::store::decode("event", &body)?)
            }
            _ => false,
        };
        entries.extend(logged(
            row.get(0)?,
            row.get(1)?,
            seq,
            acknowledged(&kind),
            is_transcript,
        ));
    }
    Ok(Some(entries))
}

/// An entry for a row of the event log.
fn logged(
    thread: Option<String>,
    project: Option<String>,
    seq: u64,
    acknowledges: bool,
    transcript: bool,
) -> Option<Entry> {
    match (thread, project) {
        (Some(thread), _) => ThreadId::new(thread).ok().map(|id| Entry::Thread {
            seq,
            id,
            acknowledges,
            transcript,
            created_subagent: None,
        }),
        (None, Some(project)) => ProjectId::new(project)
            .ok()
            .map(|id| Entry::Project { seq, id }),
        (None, None) => None,
    }
}

enum Opening {
    Snapshot(ShellText),
    Resume {
        /// The cursor was behind, so the marker names what it advanced to.
        replayed: bool,
        /// The projects again, when some have a repository to name.
        projects: Option<Value>,
        rows: Vec<Row>,
    },
}

fn open(
    conn: &Connection,
    after: Option<u64>,
    compact: bool,
    identities: &Identities,
) -> Result<(Opening, u64, Subagents), Error> {
    let mut subagents = Subagents::default();
    let head = reads::latest_sequence(conn, None)?;
    if let Some(after) = after
        && let Some(entries) = missed(conn, after, head)?
    {
        let changed = gather(conn, &entries, &mut subagents)?;
        let projects = snapshot::project_rows(conn, identities)?;
        // A project may also need a sequenced update. Reuse its resolved row.
        let mut current = HashMap::new();
        if !changed.projects.is_empty() {
            for project in &projects {
                if changed.projects.contains_key(&project.id) {
                    current.insert(&project.id, project);
                }
            }
        }
        let rows = read_rows(conn, changed, |id| {
            current
                .get(id)
                .map(|row| crate::read::project_value(row))
                .transpose()
        })?;
        let projects = crate::read::resolved_projects(&projects, head);
        let replayed = after < head;
        return Ok((
            Opening::Resume {
                replayed,
                projects,
                rows,
            },
            head,
            subagents,
        ));
    }
    let text = ShellText::read(conn, compact, identities)?;
    Ok((Opening::Snapshot(text), head, subagents))
}

pub(super) async fn subscribe<O: Outlet>(
    store: &Store,
    identities: Arc<Identities>,
    mut named: watch::Receiver<()>,
    input: Input,
    resend: Duration,
    out: &mut O,
) -> Result<(), Stop> {
    let mut feed = Feed::new(store.subscribe(), |_: &Entry| 128, pick);
    let compact = input.compact_shell == Some(true);
    let intern = input.compact_ids == Some(true);
    let marker = input.request_completion_marker == Some(true);
    let after = input.after_sequence;
    let mut wire = Wire {
        resend,
        compact,
        deltas: input.accept_shell_deltas == Some(true),
        sent: IndexMap::new(),
    };
    let found = Arc::clone(&identities);
    let (opening, head, mut subagents) = store
        .read(move |conn| open(conn, after, compact, &*found))
        .await?;
    let initial = match opening {
        Opening::Snapshot(text) => {
            let mut items = vec![raw(text.item(intern))?];
            if marker {
                items.push(raw(r#"{"kind":"synchronized"}"#.to_owned())?);
            }
            items
        }
        Opening::Resume {
            replayed,
            projects,
            rows,
        } => {
            let mut items = Vec::new();
            if let Some(projects) = projects {
                items.push(raw(projects.to_string())?);
            }
            items.extend(wire.items(rows)?);
            if marker {
                let through = if replayed {
                    format!(r#","throughSequence":{head}"#)
                } else {
                    String::new()
                };
                items.push(raw(format!(r#"{{"kind":"synchronized"{through}}}"#))?);
            }
            items
        }
    };
    feed.send(out, &initial).await?;
    drop(initial);

    let mut entries: Vec<Entry> = Vec::new();
    let mut due: Option<Instant> = None;
    loop {
        let flush;
        tokio::select! {
            ready = feed.ready() => {
                ready?;
                entries.extend(feed.drain().filter(|entry| match entry {
                    Entry::Thread { seq, .. } | Entry::Project { seq, .. } => *seq > head,
                }));
                flush = entries.len() >= BATCH;
                if !entries.is_empty() && due.is_none() {
                    due = Some(Instant::now() + WINDOW);
                }
            }
            () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                flush = true;
            }
            Ok(()) = named.changed() => {
                let found = Arc::clone(&identities);
                let projects = store
                    .read(move |conn| {
                        let head = reads::latest_sequence(conn, None)?;
                        let projects = snapshot::project_rows(conn, &*found)?;
                        Ok(crate::read::resolved_projects(&projects, head))
                    })
                    .await?;
                if let Some(projects) = projects {
                    feed.send(out, &[raw(projects.to_string())?]).await?;
                }
                continue;
            }
        }
        if flush {
            due = None;
            let batch = std::mem::take(&mut entries);
            let found = Arc::clone(&identities);
            let mut known = std::mem::take(&mut subagents);
            let (rows, known) = store
                .read(move |conn| {
                    let changed = gather(conn, &batch, &mut known)?;
                    let rows = read_rows(conn, changed, |id| {
                        crate::read::project_row(conn, id, &*found)
                    })?;
                    Ok((rows, known))
                })
                .await?;
            subagents = known;
            let items = wire.items(rows)?;
            feed.send(out, &items).await?;
        }
    }
}
