//! A saved address can start leading to another computer between any two connections.

use super::*;
use crate::{FailureReason, ThreadCommand};
use std::path::Path;
use std::sync::mpsc::{self, Receiver};

struct App {
    client: Client,
    changes: Receiver<()>,
}

impl App {
    fn start(folder: &Path) -> Self {
        let (wake, changes) = mpsc::channel();
        let client = Client::start(Options {
            cache_dir: Some(folder.join("cache")),
            state_dir: Some(folder.join("pending")),
            on_changes: Box::new(move || {
                let _ = wake.send(());
            }),
            ..Options::default()
        })
        .unwrap();
        Self { client, changes }
    }

    fn wait(&self, ready: impl Fn(&crate::ServerSnapshot) -> bool) {
        self.wait_for(&server_key(), ready);
    }

    fn wait_for(&self, key: &ServerKey, ready: impl Fn(&crate::ServerSnapshot) -> bool) {
        loop {
            let _ = self.client.take_changes();
            if self.client.server(key).is_some_and(|s| ready(&s)) {
                return;
            }
            self.changes.recv_timeout(Duration::from_secs(30)).unwrap();
        }
    }

    fn blocked(&self) {
        self.wait(|s| {
            matches!(
                s.connection.phase,
                Phase::Error | Phase::Connected | Phase::Unsupported
            )
        });
        let server = self.client.server(&server_key()).unwrap();
        assert_eq!(server.connection.phase, Phase::Error);
        assert_eq!(
            server.connection.failure.as_ref().unwrap().reason,
            FailureReason::Configuration
        );
        assert_ne!(server.chats.status, SyncStatus::Live);
    }

    fn chat_status(&self, key: &ChatKey, ready: impl Fn(SyncStatus) -> bool) -> SyncStatus {
        loop {
            let _ = self.client.take_changes();
            if let Some(chat) = self.client.chat(key)
                && ready(chat.status)
            {
                return chat.status;
            }
            self.changes.recv_timeout(Duration::from_secs(30)).unwrap();
        }
    }
}

fn another(sequence: u64, old: bool) -> Arc<Fake> {
    let mut fake = Fake::small();
    fake.config["environment"]["environmentId"] = json!("another-environment");
    fake.rows[1]["title"] = json!("Other PC");
    fake.sequence = sequence;
    fake.probe_has_id = !old;
    Arc::new(fake)
}

fn question(calls: &Receiver<(String, Value)>, method: &str) -> Value {
    loop {
        let (tag, input) = calls.recv_timeout(Duration::from_secs(30)).unwrap();
        if tag == method {
            return input;
        }
    }
}

#[test]
fn an_old_sockets_last_marker_cannot_make_a_cached_chat_live() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::small());
    let pc = host(&fake);
    let app = App::start(folder.path());
    app.client.add_server(target(pc.address));
    let chat = ChatKey::new(server_key(), fake.thread_id());
    assert!(app.client.open_chat(chat.clone()));
    app.chat_status(&chat, |s| s == SyncStatus::Live);

    // Keep the old receiver open until it has applied its buffered chunk. This forces
    // the ordering where the old socket wins the race against the change notification.
    let (release, waiting) = tokio::sync::oneshot::channel();
    let key = chat.clone();
    let gate = app.client.answer(move |core| async move {
        let old = core.with(|state| {
            let (entry, changes) = state.chat(&key).unwrap();
            entry.status = SyncStatus::Synchronizing;
            changes.status = true;
            let server = state.servers.get_mut(&key.server).unwrap();
            std::mem::replace(&mut server.session, tokio::sync::watch::Sender::new(None))
        });
        let _ = waiting.await;
        drop(old);
        Ok(())
    });
    app.chat_status(&chat, |s| s == SyncStatus::Synchronizing);
    fake.push
        .send(Push::Thread(json!({"kind": "synchronized"})))
        .unwrap();
    let after = app.chat_status(&chat, |s| s != SyncStatus::Synchronizing);
    release.send(()).unwrap();
    gate.wait().unwrap();
    assert_eq!(after, SyncStatus::Cached);
}

#[test]
fn a_server_can_change_between_discovery_and_the_first_socket() {
    for background in [false, true] {
        let folder = tempfile::tempdir().unwrap();
        let other = another(100, false);
        let pc = host(&other);
        let app = App::start(folder.path());
        if background {
            app.client.set_mode(quiet(Duration::from_secs(60)));
        }
        let mut saved = target(pc.address);
        saved.environment_id = Some("original".into());
        app.client.add_server(saved);
        app.blocked();
        assert_eq!(other.requests().len(), 1);
        assert_eq!(
            other.requests()[0].0,
            if background { PROBE } else { CONFIG }
        );
        assert!(!folder.path().join("pending/s-fake.json").exists());
    }
}

#[test]
fn old_sequences_cannot_hide_a_notification_or_skip_a_fresh_list() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let dir = root.join("cache/s-fake");
    std::fs::create_dir_all(&dir).unwrap();
    let (observed, calls) = mpsc::channel();
    let mut fake = Fake::small();
    fake.observed = Some(observed);
    let list = json!({
        "savedAt": crate::time::now().epoch_millis(),
        "serverVersion": fake.config["environment"]["serverVersion"], "sequence": 100,
        "threads": fake.rows, "projects": fake.projects
    });
    std::fs::write(dir.join("shell.json"), list.to_string()).unwrap();
    std::fs::write(dir.join("config.json"), fake.config.to_string()).unwrap();
    std::fs::write(dir.join("attention.json"), r#"{"sequence":950}"#).unwrap();
    let pc = host(&Arc::new(fake));
    let app = App::start(root);
    app.client.set_mode(quiet(Duration::from_secs(60)));
    app.client.add_server(target(pc.address));
    assert!(question(&calls, ATTENTION).get("afterSequence").is_none());
    drop(app);
    let app = App::start(root);
    app.client.add_server(target(pc.address));
    assert!(question(&calls, SHELL).get("afterSequence").is_none());
}

#[test]
fn an_unrelated_machine_change_keeps_the_opening_socket_but_a_replaced_tunnel_does_not() {
    let root = tempfile::tempdir().unwrap();
    let (observed, calls) = mpsc::channel();
    let gate = Arc::<tokio::sync::Notify>::default();
    let mut fake = Fake::small();
    fake.observed = Some(observed);
    fake.config_gate = Some(gate.clone());
    let fake = Arc::new(fake);
    let pc = host(&fake);
    let app = App::start(root.path());
    let mut current = target(pc.address);
    current.link_generation = 3;
    let another = ServerTarget::new(ServerKey::new("other"), "Other", "");
    let update = |current: &ServerTarget| {
        app.client
            .set_remote_servers(vec![current.clone(), another.clone()])
    };
    update(&current);
    question(&calls, CONFIG);
    for _ in 0..4 {
        update(&current);
    }
    current.label = "Renamed".to_owned();
    update(&current);
    app.wait(|s| s.label == "Renamed");
    gate.notify_one();
    app.wait(|s| s.chats.status == SyncStatus::Live);
    let count = || {
        fake.requests()
            .iter()
            .filter(|(tag, _)| tag == CONFIG)
            .count()
    };
    assert_eq!(count(), 1);
    current.link_generation += 1;
    update(&current);
    update(&current);
    question(&calls, CONFIG);
    gate.notify_one();
    app.wait(|s| s.connection.generation == 2 && s.chats.status == SyncStatus::Live);
    assert_eq!(count(), 2);
    assert_eq!(question(&calls, SHELL)["afterSequence"], 100);
}

#[test]
fn only_the_confirmed_server_receives_a_saved_attention_cursor() {
    for (old, matches) in [(false, true), (true, true), (false, false)] {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (observed, calls) = mpsc::channel();
        let mut fake = Fake::small();
        fake.probe_has_id = !old;
        fake.observed = Some(observed);
        let fake = Arc::new(fake);
        let pc = host(&fake);
        let app = App::start(root);
        app.client.add_server(target(pc.address));
        app.wait(|s| s.chats.status == SyncStatus::Live);
        drop(app);
        let id = if matches {
            fake.config["environment"]["environmentId"].clone()
        } else {
            json!("other")
        };
        let cursor = root.join("cache/s-fake/attention.json");
        std::fs::write(
            cursor,
            json!({"environmentId": id, "sequence": 950}).to_string(),
        )
        .unwrap();
        let app = App::start(root);
        app.client.set_mode(quiet(Duration::from_secs(60)));
        app.client.add_server(target(pc.address));
        let request = question(&calls, ATTENTION);
        assert_eq!(request["afterSequence"], if matches { 950 } else { 100 });
    }
}

#[test]
fn a_foreign_list_or_chat_cannot_be_resumed_under_a_matching_config() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut fake = Fake::small();
    let id = fake.thread_id();
    let (observed, calls) = mpsc::channel();
    fake.observed = Some(observed);
    let fake = Arc::new(fake);
    let pc = host(&fake);
    let app = App::start(root);
    app.client.add_server(target(pc.address));
    app.wait(|s| s.chats.status == SyncStatus::Live);
    question(&calls, SHELL);
    drop(app);
    let dir = root.join("cache/s-fake");
    let list_path = dir.join("shell.json");
    let mut list: Value = serde_json::from_slice(&std::fs::read(&list_path).unwrap()).unwrap();
    list["environmentId"] = json!("foreign");
    std::fs::write(list_path, list.to_string()).unwrap();
    let chat = json!({
        "serverVersion": fake.config["environment"]["serverVersion"], "environmentId": "foreign",
        "sequence": 100, "projection": fake.projection, "hasMoreHistory": false
    });
    std::fs::write(
        dir.join(format!("t-{}.json", crate::http::encode(&id))),
        chat.to_string(),
    )
    .unwrap();
    let app = App::start(root);
    app.client.add_server(target(pc.address));
    app.client.open_chat(ChatKey::new(server_key(), id));
    let mut asked = Vec::new();
    while asked.len() < 2 {
        let (tag, input) = calls.recv_timeout(Duration::from_secs(30)).unwrap();
        if tag == SHELL || tag == THREAD {
            assert!(
                input.get("afterSequence").is_none(),
                "{tag} must start from a snapshot"
            );
            asked.push(tag);
        }
    }
    assert_ne!(asked[0], asked[1]);
}

fn with_wish(root: &Path) -> (Host, Vec<u8>) {
    let original = Arc::new(Fake::small());
    let pc = host(&original);
    let app = App::start(root);
    app.client.add_server(target(pc.address));
    app.wait(|s| s.chats.status == SyncStatus::Live);
    assert_eq!(
        original
            .requests()
            .iter()
            .filter(|(tag, _)| tag == CONFIG)
            .count(),
        1
    );
    assert!(!original.requests().iter().any(|(tag, _)| tag == PROBE));
    app.client.move_server(server_key(), String::new());
    app.wait(|s| s.connection.phase == Phase::Available && s.chats.status == SyncStatus::Cached);
    app.client
        .thread_command(
            ChatKey::new(server_key(), "thread-1"),
            ThreadCommand::Settle,
        )
        .wait()
        .unwrap();
    drop(app);
    let bytes = std::fs::read(root.join("pending/s-fake.json")).unwrap();
    let kept: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        kept["environmentId"],
        original.config["environment"]["environmentId"]
    );
    assert_eq!(kept["later"][0]["wish"], "settle");
    (pc, bytes)
}

#[test]
fn choosing_another_local_server_is_for_the_next_start_and_returning_resumes_only_its_work() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let pending = root.join("pending");
    let (pc, before) = with_wish(root);
    let old = pending.join("s-local.json");
    std::fs::rename(pending.join("s-fake.json"), &old).unwrap();
    std::fs::rename(root.join("cache/s-fake"), root.join("cache/s-local")).unwrap();
    let start = || {
        let app = App::start(root);
        let mut target = Client::local_server(Some(&pending)).unwrap();
        target.url = format!("ws://{}", pc.address);
        let key = target.key.clone();
        app.client.add_server(target);
        (app, key)
    };
    let second = another(100, false);
    pc.repoint(&second);
    let (app, original) = start();
    assert_eq!(original.as_str(), "local");
    app.wait_for(&original, |s| s.connection.phase == Phase::Error);
    assert!(
        app.client
            .select_local_server("stale".into())
            .wait()
            .is_err()
    );
    app.client
        .select_local_server("another-environment".into())
        .wait()
        .unwrap();
    app.client.retry(original.clone());
    app.wait_for(&original, |s| {
        s.connection.phase == Phase::Error && s.connection.attempt > 1
    });
    assert!(second.requests().iter().all(|(tag, _)| tag == CONFIG));
    drop(app);
    let (app, replacement) = start();
    assert_ne!(replacement, original);
    app.wait_for(&replacement, |s| s.chats.status == SyncStatus::Live);
    let current = app.client.server(&replacement).unwrap();
    assert!(current.this_machine);
    assert!(current.chats.threads["thread-1"].settled_at.is_none());
    assert!(app.client.server(&original).is_none());
    drop(app);
    assert_eq!(std::fs::read(&old).unwrap(), before);
    assert!(!second.requests().iter().any(|(tag, _)| tag == DISPATCH));

    let (sent, received) = mpsc::channel();
    let mut first = Fake::small();
    first.dispatched = Some(sent);
    let first = Arc::new(first);
    pc.repoint(&first);
    let (app, active) = start();
    assert_eq!(active, replacement);
    app.wait_for(&active, |s| s.connection.phase == Phase::Error);
    let kept: Value = serde_json::from_slice(&before).unwrap();
    app.client
        .select_local_server(kept["environmentId"].as_str().unwrap().into())
        .wait()
        .unwrap();
    drop(app);
    assert!(first.requests().iter().all(|(tag, _)| tag == CONFIG));
    let (_app, restored) = start();
    assert_eq!(restored, original);
    received.recv_timeout(Duration::from_secs(30)).unwrap();
    let requests = first.requests();
    let (_, command) = requests.iter().find(|(tag, _)| tag == DISPATCH).unwrap();
    assert_eq!(command["commandId"], kept["later"][0]["command"]);
}

#[test]
fn a_repointed_server_never_receives_or_supersedes_a_wish() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let (pc, before) = with_wish(root);
    for (sequence, background, old) in [
        (100, false, false),
        (1, false, false),
        (201, false, false),
        (100, true, false),
        (1, true, true),
    ] {
        let other = another(sequence, old);
        pc.repoint(&other);
        let app = App::start(root);
        if background {
            app.client.set_mode(quiet(Duration::from_secs(60)));
        }
        app.client.add_server(target(pc.address));
        app.blocked();
        let saved = app.client.server(&server_key()).unwrap();
        assert_eq!(saved.chats.status, SyncStatus::Cached);
        assert!(saved.chats.threads["thread-1"].settled_at.is_some());
        let methods: Vec<_> = other.requests().into_iter().map(|(tag, _)| tag).collect();
        let expected = match (background, old) {
            (false, _) => vec![CONFIG],
            (true, false) => vec![PROBE],
            (true, true) => vec![PROBE, CONFIG],
        };
        assert_eq!(methods, expected);
        drop(app);
        assert_eq!(
            std::fs::read(root.join("pending/s-fake.json")).unwrap(),
            before
        );
    }
    // The durable binding also guards a device whose whole display cache was evicted.
    std::fs::rename(root.join("cache"), root.join("evicted")).unwrap();
    let other = another(100, false);
    pc.repoint(&other);
    let app = App::start(root);
    app.client.add_server(target(pc.address));
    app.blocked();
    assert!(
        app.client
            .server(&server_key())
            .unwrap()
            .chats
            .threads
            .is_empty()
    );
    let mut original = Fake::small();
    let (sent, received) = mpsc::channel();
    original.dispatched = Some(sent);
    let original = Arc::new(original);
    pc.repoint(&original);
    app.client.retry(server_key());
    received.recv_timeout(Duration::from_secs(30)).unwrap();
    let kept: Value = serde_json::from_slice(&before).unwrap();
    let requests = original.requests();
    let (_, command) = requests.iter().find(|(tag, _)| tag == DISPATCH).unwrap();
    assert_eq!(command["commandId"], kept["later"][0]["command"]);
}

#[test]
fn a_saved_key_stays_bound_while_the_app_is_open() {
    let folder = tempfile::tempdir().unwrap();
    let first = Arc::new(Fake::small());
    let pc = host(&first);
    let app = App::start(folder.path());
    app.client.add_server(target(pc.address));
    app.wait(|s| s.chats.status == SyncStatus::Live);
    let other = another(100, false);
    let second = host(&other);
    app.client
        .move_server(server_key(), format!("ws://{}", second.address));
    app.wait(|s| s.connection.phase == Phase::Error || s.connection.generation > 1);
    app.blocked();
    assert_eq!(other.requests().len(), 1);
    assert_eq!(other.requests()[0].0, CONFIG);
}

#[test]
fn a_legacy_wish_without_a_known_server_is_never_claimed_by_a_new_address() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let file = root.join("pending/s-fake.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let choices = json!([{
        "command": "command:settle", "thread": "thread-1", "wish": "settle",
        "at": "2026-12-20T10:00:00.000Z", "seen": "", "tried": false
    }]);
    std::fs::write(&file, choices.to_string()).unwrap();
    let other = another(100, false);
    let pc = host(&other);
    let app = App::start(root);
    app.client.add_server(target(pc.address));
    app.blocked();
    drop(app);
    assert_eq!(std::fs::read_to_string(file).unwrap(), choices.to_string());
    assert_eq!(other.requests().len(), 1);
}

#[test]
fn explicitly_choosing_an_unrecognized_local_server_cannot_claim_old_work() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let pending = root.join("pending");
    let file = pending.join("s-local.json");
    std::fs::create_dir_all(&pending).unwrap();
    let old = r#"[{"command":"settle","thread":"thread-1","wish":"settle","at":"2026-12-20T10:00:00.000Z","seen":"","tried":false}]"#;
    std::fs::write(&file, old).unwrap();
    let other = another(100, false);
    let pc = host(&other);
    let app = App::start(root);
    let mut target = Client::local_server(Some(&pending)).unwrap();
    target.url = format!("ws://{}", pc.address);
    let key = target.key.clone();
    app.client.add_server(target);
    app.wait_for(&key, |s| s.connection.phase == Phase::Error);
    app.client
        .select_local_server("another-environment".into())
        .wait()
        .unwrap();
    drop(app);
    let fresh = Client::local_server(Some(&pending)).unwrap();
    assert_ne!(fresh.key, key);
    assert_eq!(fresh.environment_id.as_deref(), Some("another-environment"));
    assert_eq!(std::fs::read_to_string(file).unwrap(), old);
    assert_eq!(other.requests().len(), 1);
}

#[test]
fn an_unidentified_legacy_list_is_preserved_including_its_only_copy_of_a_wish() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let file = root.join("cache/s-fake/shell.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let other = another(100, false);
    let list = json!({
        "savedAt": 0, "serverVersion": "0.1.0", "sequence": 100,
        "threads": other.rows, "projects": other.projects,
        "later": [{
            "command": "command:settle", "thread": "thread-1", "wish": "settle",
            "at": "2026-12-20T10:00:00.000Z", "seen": "", "tried": false
        }]
    });
    std::fs::write(&file, list.to_string()).unwrap();
    let pc = host(&other);
    let app = App::start(root);
    app.client.add_server(target(pc.address));
    app.blocked();
    app.client.remove_server(server_key());
    app.client.answer(|_| async { Ok(()) }).wait().unwrap();
    drop(app);
    assert_eq!(std::fs::read_to_string(file).unwrap(), list.to_string());
}
