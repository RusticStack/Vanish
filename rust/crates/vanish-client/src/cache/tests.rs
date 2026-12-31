#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use serde_json::{Value, json};

fn recorded() -> ChatData {
    let text = include_str!("../../tests/fixtures/thread-projection.json");
    ChatData::from_projection(vanish_contracts::json::from_str(text).unwrap())
}

fn compact(data: &ChatData) -> ChatFile {
    ChatFile {
        environment_id: Some(EnvironmentId::new("one").unwrap()),
        format: 1,
        rows: Some(data.rows.clone()),
        projection: data.records_for_cache(),
        server_version: "v1".into(),
        sequence: 123,
        history_cursor: Some("older".into()),
        has_more_history: true,
        latest_local_turn_ordinal: Some(12),
    }
}

fn read_back(bytes: &[u8]) -> Option<Restored> {
    let text = std::str::from_utf8(bytes).ok()?;
    let file: ChatFile = vanish_contracts::json::from_str(text).ok()?;
    file.restore(bytes.len())
}

#[test]
fn compact_and_old_caches_show_the_same_rows_and_history() {
    let data = recorded();
    let old = encode(&json!({
        "serverVersion": "v1",
        "sequence": 123,
        "projection": data.to_projection(),
        "historyCursor": "older",
        "hasMoreHistory": true,
        "latestLocalTurnOrdinal": 12
    }))
    .unwrap();
    let new = encode(&compact(&data)).unwrap();
    assert!(new.len() < old.len());
    println!(
        "Recorded chat cache in bytes: {} -> {}",
        old.len(),
        new.len()
    );
    let before = read_back(&old).unwrap();
    let after = read_back(&new).unwrap();
    assert_eq!(before.sequence, after.sequence);
    assert_eq!(before.cursor, after.cursor);
    assert_eq!(before.has_more_history, after.has_more_history);
    assert_eq!(
        before.latest_local_turn_ordinal,
        after.latest_local_turn_ordinal
    );
    assert_eq!(before.data.to_projection(), after.data.to_projection());
}

#[test]
fn inherited_rows_stay_inline_and_dangling_local_references_cannot_be_resumed() {
    let mut projection = recorded().to_projection();
    let row = &mut projection.visible_turn_items[0];
    row.source_thread_id = vanish_contracts::ThreadId::new("other").unwrap();
    let item = row.item.clone();
    let data = ChatData::from_projection(projection);
    let mut value = serde_json::to_value(compact(&data)).unwrap();
    assert_eq!(value["rows"][0]["inherited"], json!(item));
    assert!(read_back(&encode(&value).unwrap()).is_some());
    value["rows"][1]["itemId"] = json!("lost-item");
    assert!(read_back(&encode(&value).unwrap()).is_none());
    let mut value = serde_json::to_value(compact(&recorded())).unwrap();
    value["format"] = json!(2);
    assert!(read_back(&encode(&value).unwrap()).is_none());
    value["rows"] = Value::Null;
    assert!(read_back(&encode(&value).unwrap()).is_none());
}

#[test]
fn only_disposable_chat_files_count_against_the_shared_budget() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut files = budget::Files::default();
    let shell = root.join("s-1/shell.json");
    let draft = root.join("pending/s-1.json");
    for protected in [&shell, &draft] {
        replace(protected, b"preserve", false).unwrap();
    }
    for i in 0..14 {
        let path = root.join(format!("s-{}/t-{i}.json", i % 2));
        replace(&path, b"x", false).unwrap();
        files.wrote(root, path, budget::MAX_FILE);
    }
    assert!(!root.join("s-0/t-0.json").exists());
    assert!(!root.join("s-1/t-1.json").exists());
    assert!(root.join("s-1/t-13.json").exists());
    for protected in [&shell, &draft] {
        assert_eq!(std::fs::read(protected).unwrap(), b"preserve");
    }
}

#[tokio::test]
async fn cancelling_a_waiter_cannot_let_an_old_writer_replace_a_new_file() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("chat.json");
    let cache = Arc::new(tokio::sync::Mutex::new(DiskCache::default()));
    let first = cache.clone().lock_owned().await;
    let (release, wait) = std::sync::mpsc::channel();
    let old = path.clone();
    let (ready, began) = tokio::sync::oneshot::channel();
    let writer = tokio::spawn(writing(move || {
        let _guard = first;
        ready.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(30)).unwrap();
        replace(&old, b"first", false)
    }));
    began.await.unwrap();
    writer.abort();
    assert!(cache.try_lock().is_err());
    release.send(()).unwrap();
    let _guard = cache.lock().await;
    replace(&path, b"second", false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);
    assert!(!root.path().join(DISPLAY_PARTIAL).exists());
}

#[test]
fn an_inventory_reaps_only_an_abandoned_display_fragment() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let server = root.join("s-1");
    let chat = server.join("t-one.json");
    replace(&chat, b"saved", false).unwrap();
    let other = root.join("s-2/t-two.json");
    let partial = server.join(DISPLAY_PARTIAL);
    let protected = [
        root.join("pending/s-1.json"),
        root.join("pending").join(DISPLAY_PARTIAL),
        root.join("drafts").join(DISPLAY_PARTIAL),
        server.join(".another.partial"),
    ];
    for path in &protected {
        replace(path, b"keep", true).unwrap();
    }

    let writing = display_lock(&server).unwrap();
    writing.lock().unwrap();
    std::fs::write(&partial, b"writing").unwrap();
    replace(&other, b"done", false).unwrap();
    budget::Files::default().wrote(root, other.clone(), 4);
    assert_eq!(std::fs::read(&partial).unwrap(), b"writing");

    drop(writing);
    budget::Files::default().wrote(root, other.clone(), 4);
    assert!(!partial.exists());
    assert_eq!(std::fs::read(&chat).unwrap(), b"saved");
    assert_eq!(std::fs::read(other).unwrap(), b"done");
    for path in &protected {
        assert_eq!(std::fs::read(path).unwrap(), b"keep");
    }
    std::fs::write(&partial, b"abandoned").unwrap();
    replace(&chat, b"new", false).unwrap();
    assert!(!partial.exists());
    assert_eq!(std::fs::read(chat).unwrap(), b"new");
}

#[tokio::test]
async fn an_offline_chat_gets_the_next_free_reader_after_one_startup_waiter() {
    let core = Core::new(
        Arc::new(crate::core::Shared::new(Box::new(|| {}))),
        crate::core::Settings {
            cache_dir: None,
            state_dir: None,
            frame: Duration::ZERO,
            creation_source: "web",
            saves_power: || None,
        },
    );
    let both = core.cache_reads.try_acquire_many(2).unwrap();
    let (release, gate) = tokio::sync::oneshot::channel();
    let opened = std::cell::Cell::new(false);
    let first = async {
        let _permit = startup_permit(&core).await.unwrap();
        gate.await.unwrap();
    };
    let second = async {
        let _permit = startup_permit(&core).await.unwrap();
        assert!(opened.get());
    };
    let chat = async {
        let _permit = core.cache_reads.clone().acquire_owned().await.unwrap();
        opened.set(true);
        release.send(()).unwrap();
    };
    tokio::join!(biased; first, second, chat, async { drop(both) });
    assert_eq!(core.cache_reads.available_permits(), 2);
}
