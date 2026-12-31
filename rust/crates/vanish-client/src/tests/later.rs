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
    assert_eq!(
        wishes["environmentId"],
        fake.config["environment"]["environmentId"]
    );
    assert_eq!(wishes["later"][0]["wish"], "settle");
    assert_eq!(wishes["later"].as_array().unwrap().len(), 2);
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
    assert_eq!(sent[0]["commandId"], wishes["later"][0]["command"]);
    assert_eq!(sent[0]["threadId"], "thread-1");
    assert_eq!(sent[0]["expectedLatestRunId"], fake.rows[1]["latestRunId"]);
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
    assert_eq!(
        saved["environmentId"],
        fake.config["environment"]["environmentId"]
    );
    assert_eq!(saved["later"][0]["command"], "command:settle");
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
    // The old list has no identity of its own. Its companion config still identifies the server.
    std::fs::write(saved.join("config.json"), fake.config.to_string()).unwrap();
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
    assert_eq!(commands[0]["commandId"], wish["later"][0]["command"]);
    assert_eq!(
        commands[0]["expectedLatestRunId"],
        fake.rows[1]["latestRunId"]
    );
}

fn synchronized(client: &Client, after: u64) {
    client
        .answer(move |core| async move {
            let mut sessions = core.with(|state| state.servers[&server_key()].commands.subscribe());
            let live = sessions.wait_for(|state| {
                matches!(state,
                    crate::core::CommandSession::Ready(session) if session.generation > after
                )
            });
            let _ready = tokio::time::timeout(Duration::from_secs(30), live)
                .await
                .unwrap()
                .unwrap();
            Ok(())
        })
        .wait()
        .unwrap();
}

#[test]
fn a_dropped_send_waits_for_the_synchronized_list_and_never_uses_an_alert_socket() {
    for quiet in [true, false] {
        let (sent_first, heard) = std::sync::mpsc::channel();
        let mut first = Fake::small();
        first.dispatched = Some(sent_first);
        first.hold_reply = true;
        let first = Arc::new(first);
        let before = host(&first);
        let client = Client::start(Options::default()).unwrap();
        client.add_server(target(before.address));
        synchronized(&client, 0);
        let (_, reply) = client.send_message(
            server_key(),
            crate::SendMessage {
                thread: "thread-1".into(),
                text: "One message".into(),
                ..Default::default()
            },
        );
        heard.recv_timeout(Duration::from_secs(30)).unwrap();
        if quiet {
            client.set_mode(Mode::Background(Quiet::default()));
            let result = reply.wait();
            assert_eq!(result, Err(crate::CommandError::ConnectionLost));
            assert_eq!(sent(&first).len(), 1);
        } else {
            let (started, waiting) = std::sync::mpsc::channel();
            let mut other = Fake::small();
            other.shell_gate = Some((started, tokio::sync::Notify::new()));
            let other = Arc::new(other);
            let next = host(&other);
            client.move_server(server_key(), format!("ws://{}", next.address));
            waiting.recv_timeout(Duration::from_secs(30)).unwrap();
            client
                .answer(|core| async move {
                    assert!(
                        core.with(|state| state.servers[&server_key()].ready_session().is_none())
                    );
                    Ok(())
                })
                .wait()
                .unwrap();
            assert!(sent(&other).is_empty());
            other.shell_gate.as_ref().unwrap().1.notify_one();
            reply.wait().unwrap();
            assert_eq!(sent(&other), sent(&first));
        }
    }
}

#[test]
fn a_lost_receipt_is_retried_only_if_the_new_list_still_needs_it() {
    for result in ["unheard", "accepted", "newer"] {
        let durable = tempfile::tempdir().unwrap();
        let (sent_first, heard) = std::sync::mpsc::channel();
        let mut first = Fake::small();
        first.dispatched = Some(sent_first);
        first.hold_reply = true;
        let first = Arc::new(first);
        let before = host(&first);
        let client = Client::start(Options {
            state_dir: Some(durable.path().to_owned()),
            ..Options::default()
        })
        .unwrap();
        client.add_server(target(before.address));
        synchronized(&client, 0);
        let draining = client.answer(|core| async move {
            core.with(|state| {
                for (thread, id) in [("thread-1", "same-id"), ("thread-2", "undo-id")] {
                    crate::later::keep(state, &chat(thread), &ThreadCommand::Settle, id, false)
                        .unwrap();
                }
            });
            crate::later::send(core, server_key()).await;
            Ok(())
        });
        heard.recv_timeout(Duration::from_secs(30)).unwrap();
        // The first wish is on the wire. The second can still be taken back locally.
        let undo = ThreadCommand::Unsettle {
            restore_unsettled_at: None,
        };
        assert!(
            client
                .thread_command(chat("thread-2"), undo)
                .wait()
                .unwrap()
                .cancelled
        );
        let saved = std::fs::read_to_string(durable.path().join("s-fake.json")).unwrap();
        assert!(saved.contains("\"same-id\"") && !saved.contains("\"undo-id\""));
        assert!(!is_settled(&client, "thread-2"));
        assert_eq!(sent(&first).len(), 1);
        let mut after = Fake::small();
        if result != "unheard" {
            let mut row = after.rows[1].clone();
            if result == "accepted" {
                row["settledAt"] = "2026-12-24T00:00:00.000Z".into();
            } else {
                row["latestRunId"] = "run:new".into();
            }
            after.since.push(json!({
                "kind": "thread.updated", "sequence": 101, "location": "active", "thread": row,
            }));
        }
        let after = Arc::new(after);
        let next = host(&after);
        drop(before);
        client.move_server(server_key(), format!("ws://{}", next.address));
        synchronized(&client, 1);
        draining.wait().unwrap();
        client
            .answer(|core| async move {
                crate::later::send(core, server_key()).await;
                Ok(())
            })
            .wait()
            .unwrap();
        if result == "unheard" {
            assert_eq!(sent(&after), sent(&first));
        } else {
            assert!(sent(&after).is_empty(), "{result}");
        }
        assert!(
            !std::fs::read_to_string(durable.path().join("s-fake.json"))
                .unwrap()
                .contains("\"same-id\"")
        );
    }
}

#[test]
fn a_new_turn_or_expired_snooze_while_the_writer_waits_stops_the_send() {
    let durable = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options {
        state_dir: Some(durable.path().to_owned()),
        ..Options::default()
    })
    .unwrap();
    client.add_server(target(host.address));
    synchronized(&client, 0);
    let mut newer = fake.rows[1].clone();
    newer["latestRunId"] = "run:newer".into();
    let update = json!({
        "kind": "thread.updated", "sequence": 101, "location": "active", "thread": newer,
    });
    client
        .answer(move |core| async move {
            let until = vanish_contracts::DateTimeUtc::parse("2099-12-30T12:00:00.000Z").unwrap();
            for (index, command) in [ThreadCommand::Settle, ThreadCommand::Snooze { until }]
                .into_iter()
                .enumerate()
            {
                let key = chat(&format!("thread-{}", index + 1));
                let guard = core.pending_writer.lock().await;
                core.with(|state| {
                    crate::later::keep(state, &key, &command, "waiting", false).unwrap();
                });
                let mut drain = std::pin::pin!(crate::later::send(core.clone(), server_key()));
                std::future::poll_fn(|cx| {
                    assert!(drain.as_mut().poll(cx).is_pending());
                    Poll::Ready(())
                })
                .await;
                core.with(|state| {
                    let (server, changes) = state.server(&server_key()).unwrap();
                    if index == 0 {
                        server
                            .shell
                            .apply(serde_json::from_value(update.clone()).unwrap(), changes);
                    } else {
                        server.clock_ahead = i64::MAX;
                    }
                });
                drop(guard);
                drain.await;
                assert!(core.with(|state| state.servers[&server_key()].later.is_empty()));
            }
            Ok(())
        })
        .wait()
        .unwrap();
    assert!(sent(&fake).is_empty());
    assert!(
        !std::fs::read_to_string(durable.path().join("s-fake.json"))
            .unwrap()
            .contains("\"waiting\"")
    );
}
