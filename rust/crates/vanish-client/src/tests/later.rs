//! Settling and snoozing while the server is away.

use super::*;
use crate::ThreadCommand;

fn chat(thread: &str) -> ChatKey {
    ChatKey::new(server_key(), thread)
}

fn is_settled(client: &Client, thread: &str) -> bool {
    client
        .server(&server_key())
        .and_then(|server| server.chats.threads.get(thread).cloned())
        .is_some_and(|row| row.settled_at.is_some())
}

fn sent(fake: &Fake) -> Vec<Value> {
    let requests = fake.requests().into_iter();
    let sent = requests.filter(|(tag, _)| tag == DISPATCH);
    sent.map(|(_, command)| command).collect()
}

#[test]
fn a_chat_settled_while_away_is_settled_later_unless_it_went_on() {
    let cache = tempfile::tempdir().unwrap();
    let durable = tempfile::tempdir().unwrap();
    let options = || Options {
        cache_dir: Some(cache.path().to_path_buf()),
        state_dir: Some(durable.path().to_path_buf()),
        ..Options::default()
    };
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(options()).unwrap();
    client.add_server(target(host.address));
    until("the list", || {
        let server = client.server(&server_key());
        server.is_some_and(|server| server.chats.status == SyncStatus::Live)
    });
    drop(host);
    until("the lost connection", || {
        phase(&client).is_some_and(|phase| phase != Phase::Connected)
    });

    let run = |thread, command| client.thread_command(chat(thread), command).wait();
    assert!(!run("thread-1", ThreadCommand::Settle).unwrap().cancelled);
    assert!(!run("thread-2", ThreadCommand::Settle).unwrap().cancelled);
    assert!(is_settled(&client, "thread-1") && is_settled(&client, "thread-2"));
    let back = ThreadCommand::Unsettle {
        restore_unsettled_at: None,
    };
    assert!(run("thread-2", back).unwrap().cancelled);
    assert!(!is_settled(&client, "thread-2"));
    assert!(!run("thread-2", ThreadCommand::Settle).unwrap().cancelled);
    assert!(run("thread-1", ThreadCommand::Archive).is_err());
    assert!(is_settled(&client, "thread-1"));

    // The app is closed and started again before the server is back, and one of them went on.
    let pending = durable.path().join("s-fake.json");
    let wishes: Value = serde_json::from_slice(&std::fs::read(&pending).unwrap()).unwrap();
    assert_eq!(wishes[0]["wish"], "settle");
    assert_eq!(wishes.as_array().unwrap().len(), 2);
    drop(client);
    let list = std::fs::read_to_string(cache.path().join("s-fake/shell.json")).unwrap();
    assert!(!list.contains("\"wish\""));
    let client = Client::start(options()).unwrap();
    client.add_server(ServerTarget::new(server_key(), "Fake PC", ""));
    until("the list of the last run", || {
        is_settled(&client, "thread-1")
    });
    assert!(sent(&fake).is_empty());

    let mut fake = Fake::small();
    let mut row = fake.rows[2].clone();
    row["itemCount"] = json!(row["itemCount"].as_u64().unwrap() + 1);
    fake.since = vec![json!({
        "kind": "thread.updated", "sequence": 101, "location": "active", "thread": row,
    })];
    let fake = Arc::new(fake);
    let host = self::host(&fake);
    client.move_server(server_key(), format!("ws://{}", host.address));
    until("the command", || !sent(&fake).is_empty());
    settle();
    let sent = sent(&fake);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["type"], "thread.settle");
    assert_eq!(sent[0]["commandId"], wishes[0]["command"]);
    assert_eq!(sent[0]["threadId"], "thread-1");
    assert!(is_settled(&client, "thread-1") && !is_settled(&client, "thread-2"));
}

/// Its config still names the folder of the server and settings that went since.
#[test]
fn a_wish_in_the_files_of_version_0_1_0_is_not_lost() {
    let cache = tempfile::tempdir().unwrap();
    let folder = cache.path().join("s-fake");
    std::fs::create_dir_all(&folder).unwrap();
    let fake = Fake::small();
    assert!(fake.config["cwd"].is_string());
    let list = json!({
        "savedAt": 0, "serverVersion": "0.1.0", "sequence": 100,
        "threads": fake.rows, "projects": fake.projects,
        "later": [{
            "command": "command:settle", "thread": "thread-1", "wish": "settle",
            "at": "2026-12-20T10:00:00.000Z", "seen": "", "tried": false,
        }],
    });
    std::fs::write(folder.join("config.json"), fake.config.to_string()).unwrap();
    std::fs::write(folder.join("shell.json"), list.to_string()).unwrap();
    let client = Client::start(Options {
        cache_dir: Some(cache.path().to_path_buf()),
        ..Options::default()
    })
    .unwrap();
    client.add_server(ServerTarget::new(server_key(), "Fake PC", ""));
    until("the list of the last run", || {
        is_settled(&client, "thread-1")
    });
    assert!(client.server(&server_key()).unwrap().config.is_some());
    drop(client);
    let saved = std::fs::read(cache.path().join("pending/s-fake.json")).unwrap();
    let saved: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(saved[0]["command"], "command:settle");
}

#[test]
fn replacing_the_entire_cache_preserves_the_original_snooze_id() {
    let old = tempfile::tempdir().unwrap();
    let durable = tempfile::tempdir().unwrap();
    let (wake, received) = std::sync::mpsc::channel();
    let mut fake = Fake::small();
    fake.dispatched = Some(wake);
    let fake = Arc::new(fake);
    let saved = old.path().join("s-fake");
    std::fs::create_dir_all(&saved).unwrap();
    let list = json!({
        "savedAt": 0, "serverVersion": "old", "sequence": 100,
        "threads": fake.rows, "projects": fake.projects
    });
    std::fs::write(saved.join("shell.json"), list.to_string()).unwrap();
    let (wake, changes) = std::sync::mpsc::channel();
    let client = Client::start(Options {
        cache_dir: Some(old.path().to_path_buf()),
        state_dir: Some(durable.path().to_path_buf()),
        on_changes: Box::new(move || {
            let _ = wake.send(());
        }),
        ..Options::default()
    })
    .unwrap();
    client.add_server(ServerTarget::new(server_key(), "Fake PC", ""));
    while !client
        .server(&server_key())
        .is_some_and(|s| s.chats.threads.contains_key("thread-1"))
    {
        changes.recv_timeout(Duration::from_secs(30)).unwrap();
        let _ = client.take_changes();
    }
    let until = vanish_contracts::DateTimeUtc::parse("2099-12-30T12:00:00.000Z").unwrap();
    client
        .thread_command(chat("thread-1"), ThreadCommand::Snooze { until })
        .wait()
        .unwrap();
    let journal = durable.path().join("s-fake.json");
    let wish: Value = serde_json::from_slice(&std::fs::read(&journal).unwrap()).unwrap();
    drop(client);
    old.close().unwrap();

    let host = host(&fake);
    let client = Client::start(Options {
        state_dir: Some(durable.path().to_path_buf()),
        ..Options::default()
    })
    .unwrap();
    client.add_server(target(host.address));
    received.recv_timeout(Duration::from_secs(30)).unwrap();
    drop(client);
    let commands = sent(&fake);
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0]["commandId"], wish[0]["command"]);
}
