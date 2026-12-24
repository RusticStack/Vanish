//! Chats from another program, and what leaves the database again: deleted content and old
//! events. There is no TypeScript recording of these, so the cases are written here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, ProjectId, ProviderDriverKind, ThreadId,
};
use vanish_core::model::{
    DomainEvent, ImportOrigin, ImportedChat, ImportedThread, ProjectRecord, Records, Write,
};
use vanish_core::store::{Store, reads};
use vanish_core::testing::{Fixture, decode};
use vanish_db::Database;

const THREAD: &str = "import:codex:active";

fn at(millis: i64) -> DateTimeUtc {
    DateTimeUtc::from_epoch_millis(millis).unwrap()
}

fn thread_id() -> ThreadId {
    ThreadId::new(THREAD).unwrap()
}

fn origin() -> ImportOrigin {
    ImportOrigin {
        driver: ProviderDriverKind::new("codex").unwrap(),
        native_session_id: "active".to_owned(),
    }
}

/// The events today's session importer writes for one chat.
fn recorded() -> Vec<Value> {
    let fixture = Fixture::load("writes").unwrap();
    fixture.cases[0]["events"].as_array().unwrap().clone()
}

fn payloads<T: serde::de::DeserializeOwned>(events: &[Value], kind: &str) -> Vec<T> {
    events
        .iter()
        .filter(|event| event["type"] == kind)
        .map(|event| decode(&event["payload"], kind).unwrap())
        .collect()
}

fn chat(title: &str, updated_at: &str) -> ImportedThread {
    let events = recorded();
    let mut thread = events[0]["payload"].clone();
    thread["title"] = json!(title);
    thread["updatedAt"] = json!(updated_at);
    let thread: OrchestrationV2AppThread = decode(&thread, "thread").unwrap();
    let project = ProjectRecord {
        project_id: thread.project_id.clone(),
        title: "Imported".to_owned(),
        has_custom_title: false,
        workspace_root: "/work/imported".to_owned(),
        default_model_selection: None,
        default_thread_env_mode: None,
        auto_pull: false,
        favicon_path: None,
        project_icon: None,
        scripts: Vec::new(),
        tracked_folders: Vec::new(),
        pinned_at: None,
        archived_at: None,
        created_at: at(0),
        updated_at: at(0),
        deleted_at: None,
    };
    ImportedThread {
        origin: origin(),
        fork: false,
        records: Records {
            projects: vec![project],
            threads: vec![thread],
            messages: payloads(&events, "message.updated"),
            turn_items: payloads(&events, "turn-item.updated"),
            provider_threads: payloads(&events, "provider-thread.updated"),
            ..Records::default()
        },
    }
}

async fn open(dir: &tempfile::TempDir) -> Store {
    let db = Database::open(dir.path().join("store.sqlite")).unwrap();
    Store::open(db).await.unwrap()
}

async fn import(store: &Store, imported: ImportedThread, now: i64) -> (ThreadId, bool) {
    let imported = store
        .transact(move |tx| tx.import_thread(imported, at(now)))
        .await
        .unwrap();
    (imported.thread_id, imported.created)
}

async fn known(store: &Store) -> ImportedChat {
    store
        .read(|conn| reads::imported_chat(conn, &origin()))
        .await
        .unwrap()
        .unwrap()
}

async fn thread(store: &Store) -> OrchestrationV2AppThread {
    store
        .read(|conn| reads::thread(conn, &thread_id()))
        .await
        .unwrap()
        .unwrap()
}

/// Messages and items of the chat.
async fn history(store: &Store) -> (usize, usize) {
    store
        .read(|conn| {
            Ok((
                reads::messages(conn, &thread_id())?.len(),
                reads::turn_items(conn, &thread_id())?.len(),
            ))
        })
        .await
        .unwrap()
}

/// Rows of the message search index.
async fn indexed(store: &Store) -> i64 {
    store
        .read(|conn| {
            Ok(conn.query_row("SELECT COUNT(*) FROM search", [], |row| row.get(0))?)
        })
        .await
        .unwrap()
}

async fn write_events(store: &Store, events: Vec<Value>) {
    let events: Vec<DomainEvent> = events
        .iter()
        .map(|event| decode(event, "event").unwrap())
        .collect();
    let write = Write {
        events,
        ..Write::default()
    };
    store.transact(move |tx| tx.write(write)).await.unwrap();
}

fn event(id: &str, kind: &str, payload: Value) -> Value {
    json!({
        "id": id,
        "type": kind,
        "threadId": THREAD,
        "occurredAt": "2026-03-01T00:00:00.000Z",
        "payload": payload,
    })
}

#[tokio::test]
async fn a_chat_is_imported_once_and_then_brought_up_to_date() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir).await;
    let mut publications = store.subscribe();
    let (id, created) = import(&store, chat("First", "2026-01-01T00:00:00.000Z"), 1).await;
    assert_eq!((id, created), (thread_id(), true));
    let publication = publications.try_recv().unwrap();
    assert_eq!(publication.project_events.len(), 1);
    assert_eq!(publication.events.len(), 1);
    assert_eq!(history(&store).await, (2, 2));
    let existing = known(&store).await;
    assert!(!existing.ran_here);
    assert_eq!(existing.project_id, thread(&store).await.project_id);
    assert_eq!(
        existing.updated_at,
        Some(DateTimeUtc::parse("2026-01-01T00:00:00.000Z").unwrap())
    );
    let project = ProjectId::new(existing.project_id.as_str()).unwrap();
    let title = store
        .read(move |conn| Ok(reads::project(conn, &project)?.unwrap().title))
        .await
        .unwrap();
    assert_eq!(title, "Imported");

    // The vendor's transcript grew and the other program renamed the chat.
    let mut next = chat("Second", "2026-01-02T00:00:00.000Z");
    let mut extra = next.records.messages[0].clone();
    extra.id = vanish_contracts::MessageId::new("extra").unwrap();
    next.records.messages.push(extra);
    let (id, created) = import(&store, next, 2).await;
    assert_eq!((id, created), (thread_id(), false));
    assert_eq!(thread(&store).await.title, "Second");
    assert_eq!(history(&store).await, (3, 2));
    // The replaced messages left the search index with their rows.
    assert!(indexed(&store).await <= 3);
    // The project is not made twice.
    publications.try_recv().unwrap();
    assert!(publications.try_recv().is_err());
}

#[tokio::test]
async fn what_the_user_changed_here_stays() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir).await;
    import(&store, chat("First", "2026-01-01T00:00:00.000Z"), 1).await;
    let mut renamed = json!(thread(&store).await);
    renamed["title"] = json!("Mine");
    renamed["pinnedAt"] = json!("2026-02-01T00:00:00.000Z");
    write_events(
        &store,
        vec![event("e1", "thread.metadata-updated", renamed)],
    )
    .await;

    let mut next = chat("Second", "2026-01-02T00:00:00.000Z");
    next.records.messages.truncate(1);
    import(&store, next, 2).await;
    let after = thread(&store).await;
    assert_eq!(after.title, "Mine");
    assert!(after.pinned_at.is_some());
    assert_eq!(history(&store).await.0, 1);
    // Told apart from what the importer itself set, also the next time.
    import(&store, chat("Third", "2026-01-03T00:00:00.000Z"), 3).await;
    assert_eq!(thread(&store).await.title, "Mine");
}

#[tokio::test]
async fn a_chat_that_ran_here_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir).await;
    import(&store, chat("First", "2026-01-01T00:00:00.000Z"), 1).await;
    let fixture = Fixture::load("writes").unwrap();
    let mut run = fixture
        .cases
        .iter()
        .flat_map(|case| case["events"].as_array().unwrap())
        .find(|event| event["type"] == "run.updated")
        .unwrap()["payload"]
        .clone();
    run["threadId"] = json!(THREAD);
    write_events(&store, vec![event("e2", "run.created", run)]).await;
    assert!(known(&store).await.ran_here);

    let (_, created) = import(&store, chat("Second", "2026-01-02T00:00:00.000Z"), 2).await;
    assert!(!created);
    assert_eq!(thread(&store).await.title, "First");
    let runs = store
        .read(|conn| reads::runs(conn, &thread_id()))
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
}

#[tokio::test]
async fn a_session_started_here_is_not_imported_over() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir).await;
    let records = chat("Started here", "2026-01-01T00:00:00.000Z").records;
    store.transact(move |tx| tx.load(&records)).await.unwrap();
    let existing = known(&store).await;
    assert!(existing.ran_here);
    assert_eq!(existing.updated_at, None);
    let (_, created) = import(&store, chat("Other", "2026-01-02T00:00:00.000Z"), 2).await;
    assert!(!created);
    assert_eq!(thread(&store).await.title, "Started here");
}

#[tokio::test]
async fn a_copy_is_taken_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir).await;
    let mut imported = chat("Open elsewhere", "2026-01-01T00:00:00.000Z");
    imported.fork = true;
    import(&store, imported, 1).await;
    let pending = |session: &'static str| {
        let origin = ImportOrigin {
            native_session_id: session.to_owned(),
            ..origin()
        };
        store.read(move |conn| reads::import_fork_pending(conn, &thread_id(), &origin))
    };
    assert!(pending("active").await.unwrap());
    // Moved to another program before its first message, the chat has nothing to copy.
    assert!(!pending("other").await.unwrap());
    store
        .transact(|tx| tx.import_forked(&thread_id()))
        .await
        .unwrap();
    assert!(!pending("active").await.unwrap());
}

async fn event_types(store: &Store) -> Vec<String> {
    store
        .read(|conn| {
            Ok(reads::events_after(conn, Some(&thread_id()), 0, None, 100)?
                .iter()
                .map(|stored| json!(stored.event)["type"].as_str().unwrap().to_owned())
                .collect())
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn a_deleted_thread_keeps_only_that_it_was_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir).await;
    import(&store, chat("Secret plans", "2026-01-01T00:00:00.000Z"), 1).await;
    let message = json!(chat("x", "2026-01-01T00:00:00.000Z").records.messages[0]);
    write_events(&store, vec![event("e3", "message.updated", message)]).await;
    // Nothing happens to a thread that is not deleted.
    assert_eq!(store.purge_deleted_thread(&thread_id()).await.unwrap(), 0);
    let was_deleted = || store.read(|conn| reads::session_was_deleted(conn, &origin()));
    assert!(!was_deleted().await.unwrap());
    assert_eq!(history(&store).await, (2, 2));

    let mut deleted = json!(thread(&store).await);
    deleted["deletedAt"] = json!("2026-03-01T00:00:00.000Z");
    write_events(&store, vec![event("e4", "thread.deleted", deleted)]).await;
    let waiting = || store.read(reads::unpurged_thread_ids);
    assert_eq!(waiting().await.unwrap(), [thread_id()]);
    assert!(store.purge_deleted_thread(&thread_id()).await.unwrap() > 0);
    assert_eq!(history(&store).await, (0, 0));
    assert_eq!(indexed(&store).await, 0);
    assert_eq!(thread(&store).await.title, "Deleted thread");
    assert_eq!(waiting().await.unwrap(), []);
    assert_eq!(
        event_types(&store).await,
        ["thread.created", "thread.deleted"]
    );
    let text = store
        .read(|conn| {
            Ok(json!(
                reads::events_after(conn, Some(&thread_id()), 0, None, 100)?
                    .iter()
                    .map(|stored| json!(stored.event))
                    .collect::<Vec<_>>()
            )
            .to_string())
        })
        .await
        .unwrap();
    assert!(!text.contains("Secret plans"), "{text}");
    // Safe to run again.
    assert_eq!(store.purge_deleted_thread(&thread_id()).await.unwrap(), 0);
    // An import can still tell that the user did not want it.
    assert!(was_deleted().await.unwrap());
    let known = store.read(|conn| reads::imported_chat(conn, &origin()));
    assert_eq!(known.await.unwrap(), None);
}

#[tokio::test]
async fn old_events_go_but_the_newest_of_each_thread() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir).await;
    import(&store, chat("First", "2026-01-01T00:00:00.000Z"), 1).await;
    let renamed = json!(thread(&store).await);
    write_events(
        &store,
        vec![event("e5", "thread.metadata-updated", renamed)],
    )
    .await;
    let before = event_types(&store).await;
    assert_eq!(before.len(), 2);
    let pruned = |before: &'static str| {
        store.transact(move |tx| tx.prune_events(DateTimeUtc::parse(before).unwrap()))
    };
    assert_eq!(pruned("1969-01-01T00:00:00.000Z").await.unwrap(), 0);
    // The import's own event and the project's one are old; each stream keeps its last.
    assert_eq!(pruned("2030-01-01T00:00:00.000Z").await.unwrap(), 1);
    assert_eq!(event_types(&store).await, ["thread.metadata-updated"]);
    assert_eq!(history(&store).await, (2, 2));
}
