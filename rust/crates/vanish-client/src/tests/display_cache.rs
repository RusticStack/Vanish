use std::fs;
use std::path::Path;
use std::sync::mpsc;

use super::*;

struct Open {
    client: Client,
    changes: mpsc::Receiver<()>,
}

impl Open {
    fn new(dir: &Path, target: ServerTarget, status: SyncStatus) -> Self {
        let (wake, changes) = mpsc::channel();
        let client = Client::start(Options {
            cache_dir: Some(dir.to_owned()),
            on_changes: Box::new(move || {
                let _ = wake.send(());
            }),
            ..Options::default()
        })
        .unwrap();
        client.add_server(target);
        let open = Self { client, changes };
        open.when(|client| {
            client
                .server(&server_key())
                .is_some_and(|s| s.chats.status == status)
        });
        open
    }

    fn save(&self) {
        self.client
            .answer(|core| async move {
                crate::cache::save_server(&core, &server_key()).await;
                Ok(())
            })
            .wait()
            .unwrap();
    }

    fn when(&self, ready: impl Fn(&Client) -> bool) {
        while !ready(&self.client) {
            self.changes.recv_timeout(Duration::from_secs(30)).unwrap();
            let _ = self.client.take_changes();
        }
    }
}

#[test]
fn an_open_chat_can_go_live_while_every_display_reader_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let chat = ChatKey::new(server_key(), fake.thread_id());
    let open = Open::new(dir.path(), target(host.address), SyncStatus::Live);
    let reads = open
        .client
        .answer(|core| async move { Ok(core.cache_reads.clone()) })
        .wait()
        .unwrap();
    let blocked = reads.try_acquire_many(2).unwrap();
    for index in 0..10 {
        open.client.add_server(ServerTarget::new(
            ServerKey::new(format!("other-{index}")),
            "Peer",
            "",
        ));
    }
    assert!(open.client.open_chat(chat.clone()));
    open.when(|client| {
        client
            .chat(&chat)
            .is_some_and(|c| c.status == SyncStatus::Live)
    });
    assert_eq!(reads.available_permits(), 0);
    assert!(open.client.chat(&chat).unwrap().data.is_some());
    drop(blocked);
    drop(open);

    let offline = ServerTarget::new(server_key(), "Fake PC", "");
    let open = Open::new(dir.path(), offline, SyncStatus::Cached);
    let stale = chat.clone();
    let empty = open
        .client
        .answer(move |core| async move {
            let replace = || {
                core.with(|state| {
                    let server = state.servers.get_mut(&stale.server).unwrap();
                    server
                        .chats
                        .insert(stale.thread.clone(), crate::chat_sync::ChatEntry::default());
                })
            };
            replace();
            let held = core.cache_reads.try_acquire_many(2).unwrap();
            tokio::join!(
                biased;
                crate::cache::restore_chat(&core, &stale),
                async { replace(); drop(held); }
            );
            Ok(core.with(|state| {
                state.servers[&stale.server].chats[&stale.thread]
                    .data
                    .is_none()
            }))
        })
        .wait()
        .unwrap();
    assert!(empty, "a queued read belongs only to the original chat");
    assert!(open.client.open_chat(chat.clone()));
    open.when(|client| {
        client
            .chat(&chat)
            .is_some_and(|c| c.status == SyncStatus::Cached)
    });
    assert!(open.client.chat(&chat).unwrap().data.is_some());
}

#[test]
fn project_enrichment_survives_offline_without_replacing_the_config() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let open = Open::new(dir.path(), target(host.address), SyncStatus::Live);
    let client = &open.client;
    open.save();
    let config = dir.path().join("s-fake/config.json");
    // Whitespace keeps the file valid while making a replacement observable.
    let mut marked = fs::read(&config).unwrap();
    marked.push(b'\n');
    fs::write(&config, &marked).unwrap();
    let mut replacements = 0;
    for _ in 0..100 {
        client
            .answer(|core| async move {
                core.with(|state| {
                    state
                        .servers
                        .get_mut(&server_key())
                        .unwrap()
                        .shell
                        .view
                        .sequence += 1
                });
                crate::cache::save_server(&core, &server_key()).await;
                Ok(())
            })
            .wait()
            .unwrap();
        if fs::read(&config).unwrap() != marked {
            replacements += 1;
            fs::write(&config, &marked).unwrap();
        }
    }
    println!("Config replacements over 100 shell changes: {replacements}");
    let mut project = fake.projects[0].clone();
    project["repositoryIdentity"] = json!({
        "canonicalKey": "github.com/acme/demo",
        "locator": { "source": "git-remote", "remoteName": "origin",
            "remoteUrl": "https://github.com/acme/demo" }
    });
    let update = json!({
        "kind": "snapshot", "resolvedRepositoryIdentityRoots": [project["workspaceRoot"]],
        "snapshot": {
            "schemaVersion": 2, "snapshotSequence": 200,
            "threads": [], "projects": [project], "archivedThreads": []
        }
    });
    let update = vanish_contracts::json::from_str(&update.to_string()).unwrap();
    client
        .answer(move |core| async move {
            core.with(|state| {
                let (server, changes) = state.server(&server_key()).unwrap();
                server.shell.apply(update, changes);
                assert_eq!(server.shell.view.sequence, 200);
            });
            Ok(())
        })
        .wait()
        .unwrap();
    open.save();
    drop(open);

    let offline = ServerTarget::new(server_key(), "Fake PC", "");
    let open = Open::new(dir.path(), offline, SyncStatus::Cached);
    let restored = open.client.server(&server_key()).unwrap();
    assert_eq!(restored.chats.sequence, 200);
    assert_eq!(
        json!(restored.chats.projects[0].repository_identity),
        project["repositoryIdentity"]
    );
    assert_eq!(replacements, 0);
    assert_eq!(fs::read(config).unwrap(), marked);
}

#[test]
fn retrying_one_failed_replacement_preserves_the_other_file() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let open = Open::new(dir.path(), target(host.address), SyncStatus::Live);
    open.save();
    let config = dir.path().join("s-fake/config.json");
    let list = dir.path().join("s-fake/shell.json");
    let change = |label: &'static str| {
        open.client
            .answer(move |core| async move {
                core.with(|state| {
                    let server = state.servers.get_mut(&server_key()).unwrap();
                    server.shell.view.sequence += 1;
                    Arc::make_mut(server.config.as_mut().unwrap())
                        .environment
                        .label = label.to_owned();
                });
                Ok(())
            })
            .wait()
            .unwrap();
        open.save();
    };
    fs::remove_file(&list).unwrap();
    fs::create_dir(&list).unwrap();
    change("Renamed");
    let mut marked = fs::read(&config).unwrap();
    let value: Value = serde_json::from_slice(&marked).unwrap();
    assert_eq!(value["environment"]["label"], "Renamed");
    marked.push(b'\n');
    fs::write(&config, &marked).unwrap();
    fs::remove_dir(&list).unwrap();
    open.save();
    let saved: Value = serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
    assert_eq!(saved["sequence"], 101);
    assert_eq!(fs::read(&config).unwrap(), marked);

    fs::remove_file(&config).unwrap();
    fs::create_dir(&config).unwrap();
    change("Again");
    let mut marked = fs::read(&list).unwrap();
    let saved: Value = serde_json::from_slice(&marked).unwrap();
    assert_eq!(saved["sequence"], 102);
    marked.push(b'\n');
    fs::write(&list, &marked).unwrap();
    fs::remove_dir(&config).unwrap();
    open.save();
    let saved: Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
    assert_eq!(saved["environment"]["label"], "Again");
    assert_eq!(fs::read(list).unwrap(), marked);
}
