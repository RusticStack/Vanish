//! A Vanish server with invented threads, to try and measure a client without agents or a
//! database. Prints its address, and answers until it is killed.
//!
//! `cargo run --release --example fake_server -- [threads] [streaming chats] [port] [projects]
//! [pieces a second] [startup revision]`
//!
//! The Windows startup harness gives each launch a different first title and, for the normal
//! launch path, a fresh VANISH_MEASURE_RUNTIME in which to announce this server.
//! With VANISH_MEASURE_STATS it can ask for counters by sending "sample" on stdin.
//!
//! It keeps names, pins, settled marks and deletions, refuses the name "refuse me", and lets
//! the last answer of the first chats grow by 30 pieces a second. Their rows in the list change
//! once a second, as those of a real server do. At one piece a second the list stays as it is and
//! each piece is printed with the time it left, in microseconds since 1970: what an app does then,
//! it does for that piece.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use vanish_rpc::{Exit, Json, Request, ServeOptions, Service, Sink, ws};

const TITLES: [&str; 8] = [
    "Fix the login redirect",
    "Add rate limits to the API",
    "Upgrade the build tools",
    "Investigate slow start",
    "Write the migration guide",
    "Remove the old settings page",
    "Tests fail on Windows",
    "Make search ignore accents",
];
const NOW: i64 = 1_798_000_000_000;

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn time(millis: i64) -> Value {
    json!(vanish_contracts::DateTimeUtc::from_epoch_millis(millis).unwrap())
}

struct State {
    sequence: u64,
    threads: Vec<Value>,
    /// What was written into the answer of each streaming chat.
    answers: Vec<String>,
    pieces: u64,
    /// What the open chat asked to resume from.
    after: Option<u64>,
}

struct Fake {
    config: Value,
    projects: Vec<Value>,
    projection: Value,
    startup: bool,
    state: Mutex<State>,
    shell: broadcast::Sender<Value>,
    chats: broadcast::Sender<(String, Value)>,
    /// A writer need not have a subscriber. Count successful sends separately.
    delivered: Vec<AtomicU64>,
}

fn thread_id(index: usize) -> String {
    format!("thread-{index}")
}

impl Fake {
    fn new(threads: usize, streaming: usize, projects: usize, revision: Option<usize>) -> Self {
        let project = fixture(include_str!("../tests/fixtures/project-shell.json"));
        let projects: Vec<Value> = (0..projects)
            .map(|index| {
                let mut project = project.clone();
                if index > 0 {
                    project["id"] = format!("project-{index}").into();
                    project["title"] = format!("project-{index}").into();
                    project["workspaceRoot"] = format!("/fixture/{index}").into();
                }
                project
            })
            .collect();
        let row = fixture(include_str!("../tests/fixtures/thread-shell.json"));
        let threads = (0..threads)
            .map(|index| {
                let mut row = row.clone();
                let updated = NOW - i64::try_from(index).unwrap() * 60_000;
                row["id"] = thread_id(index).into();
                row["title"] = format!("{} {index}", TITLES[index % TITLES.len()]).into();
                if index == 0
                    && let Some(number) = revision
                {
                    row["title"] = format!("Launch {number}").into();
                }
                row["projectId"] = projects[index % projects.len()]["id"].clone();
                for name in [
                    "createdAt",
                    "latestUserMessageAt",
                    "latestUserAuthoredMessageAt",
                    "latestRunRequestedAt",
                    "latestRunStartedAt",
                    "latestRunCompletedAt",
                    "updatedAt",
                ] {
                    row[name] = time(updated);
                }
                row["status"] = if index < streaming {
                    "running"
                } else {
                    "completed"
                }
                .into();
                row
            })
            .collect();
        let mut config: Value = fixture(include_str!("../tests/fixtures/server-config.json"));
        // The recorded server is older than this command.
        if let Some(rules) = config["keybindings"].as_array_mut() {
            rules.push(json!({ "command": "commandPalette.toggle", "shortcut": {
                "key": "k", "metaKey": false, "ctrlKey": false, "shiftKey": false,
                "altKey": false, "modKey": true,
            } }));
        }
        Self {
            config,
            projects,
            projection: fixture(include_str!("../tests/fixtures/thread-projection.json")),
            startup: revision.is_some() && streaming == 0,
            state: Mutex::new(State {
                sequence: 100 + u64::try_from(revision.unwrap_or_default()).unwrap(),
                threads,
                answers: vec![String::new(); streaming],
                pieces: 0,
                after: None,
            }),
            shell: broadcast::Sender::new(1024),
            chats: broadcast::Sender::new(1024),
            delivered: (0..streaming).map(|_| AtomicU64::default()).collect(),
        }
    }

    fn snapshot(&self) -> Value {
        let state = self.state.lock().unwrap();
        json!({ "kind": "snapshot", "snapshot": {
            "schemaVersion": 2, "snapshotSequence": state.sequence,
            "projects": self.projects, "threads": state.threads, "archivedThreads": [],
        }})
    }

    /// The recorded chat under this id, its last answer still being written if it streams.
    fn chat(&self, id: &str, after: Option<u64>) -> Option<Value> {
        let mut state = self.state.lock().unwrap();
        if id == "thread-0" {
            state.after = after;
            // Only the list changes between launches. A resumed chat must show its
            // cached messages, without a new snapshot hiding a failed restoration.
            if self.startup && after.is_some_and(|sequence| sequence > 0) {
                return None;
            }
        }
        let index = state.threads.iter().position(|thread| thread["id"] == id);
        let mut chat = self.projection.clone();
        chat["thread"]["id"] = id.into();
        if let Some(index) = index {
            chat["thread"]["title"] = state.threads[index]["title"].clone();
            if let Some(answer) = state.answers.get(index) {
                let message = last_answer(&mut chat);
                message["text"] = answer.clone().into();
                message["streaming"] = true.into();
            }
        }
        Some(json!({ "kind": "snapshot", "snapshotSequence": state.sequence, "projection": chat }))
    }

    fn workload(&self) -> Value {
        let state = self.state.lock().unwrap();
        let delivered: Vec<_> = self
            .delivered
            .iter()
            .map(|count| count.load(Ordering::Relaxed))
            .collect();
        json!({ "afterSequence": state.after, "piecesPerWriter": state.pieces, "delivered": delivered })
    }

    fn dispatch(&self, command: &Value) -> Exit {
        let mut state = self.state.lock().unwrap();
        let id = &command["threadId"];
        let Some(index) = state.threads.iter().position(|thread| thread["id"] == *id) else {
            return Exit::die("No such thread");
        };
        let thread = &mut state.threads[index];
        match command["type"].as_str().unwrap_or_default() {
            "thread.metadata.update" if command["title"] == "refuse me" => {
                return Exit::die("The server refuses this name");
            }
            "thread.metadata.update" => thread["title"] = command["title"].clone(),
            "thread.pin" => thread["pinnedAt"] = time(NOW),
            "thread.unpin" => thread["pinnedAt"] = Value::Null,
            "thread.settle" => thread["settledOverride"] = "settled".into(),
            "thread.unsettle" => thread["settledOverride"] = "active".into(),
            "thread.visit" => thread["lastVisitedAt"] = command["visitedAt"].clone(),
            "thread.delete" => {}
            _ => return Exit::die("Not something the invented server does"),
        }
        let thread = thread.clone();
        state.sequence += 1;
        let sequence = state.sequence;
        let item = if command["type"] == "thread.delete" {
            state.threads.remove(index);
            json!({ "kind": "thread.removed", "sequence": sequence, "threadId": id,
                    "location": "active" })
        } else {
            json!({ "kind": "thread.updated", "sequence": sequence, "location": "active",
                    "thread": thread })
        };
        let _ = self.shell.send(item);
        Exit::success(&json!({ "sequence": sequence }))
    }

    /// Adds a piece to the answer of every streaming chat.
    fn write(&self, piece: &str) {
        let mut chat = self.projection.clone();
        let message = last_answer(&mut chat)["id"].clone();
        let mut state = self.state.lock().unwrap();
        state.pieces += 1;
        for index in 0..state.answers.len() {
            state.sequence += 1;
            let offset = state.answers[index].encode_utf16().count();
            state.answers[index].push_str(piece);
            let item = json!({
                "kind": "text-delta", "sequence": state.sequence, "target": "message",
                "id": message, "offset": offset, "chunk": piece, "occurredAt": time(NOW),
            });
            let _ = self.chats.send((thread_id(index), item));
        }
    }

    /// Tells the list that the streaming chats go on.
    fn touch(&self, second: i64) {
        let mut state = self.state.lock().unwrap();
        for index in 0..state.answers.len() {
            state.sequence += 1;
            state.threads[index]["updatedAt"] = time(NOW + second * 1000);
            let _ = self.shell.send(json!({
                "kind": "thread.updated", "sequence": state.sequence, "location": "active",
                "thread": state.threads[index],
            }));
        }
    }
}

fn last_answer(chat: &mut Value) -> &mut Value {
    let messages = chat["messages"].as_array_mut().unwrap();
    let is_answer = |message: &&mut Value| message["role"] == "assistant";
    messages.iter_mut().rev().find(is_answer).unwrap()
}

fn raw(value: &Value) -> Json {
    serde_json::value::to_raw_value(value).unwrap()
}

impl Service for Fake {
    async fn call(self: Arc<Self>, request: Request, mut sink: Sink) -> Exit {
        let payload: Value = serde_json::from_str(request.payload.get()).unwrap();
        // Subscribed before the snapshot is read, so that nothing falls between them.
        let mut shell = self.shell.subscribe();
        let mut chats = self.chats.subscribe();
        let synchronized = json!({ "kind": "synchronized" });
        let mut delivered = None;
        let first = match request.tag.as_str() {
            "server.probe" => return Exit::success(&json!({})),
            "orchestration.dispatchCommand" => return self.dispatch(&payload),
            "subscribeServerConfig" => {
                vec![json!({ "version": 1, "type": "snapshot", "config": self.config })]
            }
            // No project has a picture.
            "assets.createUrl" => {
                return Exit::success(&json!({
                    "relativeUrl": "/api/assets/none/project-favicon-missing",
                    "expiresAt": NOW + 86_400_000,
                }));
            }
            "orchestration.subscribeShell" => vec![self.snapshot(), synchronized],
            "orchestration.subscribeThread" => {
                let id = payload["threadId"].as_str().unwrap();
                delivered = id
                    .strip_prefix("thread-")
                    .and_then(|index| index.parse::<usize>().ok())
                    .and_then(|index| self.delivered.get(index));
                let mut items: Vec<_> = self
                    .chat(id, payload["afterSequence"].as_u64())
                    .into_iter()
                    .collect();
                items.push(synchronized);
                items
            }
            "orchestration.subscribeAttention" => {
                vec![json!({ "kind": "synchronized", "sequence": 100 })]
            }
            other => {
                eprintln!("asked for {other}, which the invented server does not do");
                return Exit::die("Not something the invented server does");
            }
        };
        for item in first {
            if sink.send(&[raw(&item)]).await.is_err() {
                return Exit::void();
            }
        }
        loop {
            let item = match request.tag.as_str() {
                "orchestration.subscribeShell" => shell.recv().await.ok(),
                "orchestration.subscribeThread" => match chats.recv().await {
                    Ok((id, _)) if payload["threadId"] != id => continue,
                    received => received.ok().map(|(_, item)| item),
                },
                _ => std::future::pending().await,
            };
            let Some(item) = item else {
                return Exit::void();
            };
            if sink.send(&[raw(&item)]).await.is_err() {
                return Exit::void();
            }
            if let Some(count) = delivered {
                count.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

#[tokio::main]
async fn main() {
    let mut numbers = std::env::args().skip(1).map(|text| text.parse().unwrap());
    let threads = numbers.next().unwrap_or(200);
    let streaming = numbers.next().unwrap_or(0).min(threads);
    let port = u16::try_from(numbers.next().unwrap_or(0)).unwrap();
    let projects = numbers.next().unwrap_or(1).max(1);
    let pieces = u64::try_from(numbers.next().unwrap_or(30).max(1)).unwrap();
    let fake = Arc::new(Fake::new(threads, streaming, projects, numbers.next()));
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let _owner = std::env::var_os("VANISH_MEASURE_RUNTIME").map(|folder| {
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir(&folder).unwrap();
        let owner = std::fs::File::create_new(folder.join("server-owner.lock")).unwrap();
        owner.try_lock().unwrap();
        let record = json!({
            "pid": std::process::id(),
            "origin": format!("http://{address}"),
            "serverVersion": vanish_client::VERSION,
        });
        std::fs::write(folder.join("server-runtime.json"), record.to_string()).unwrap();
        owner
    });
    println!("ws://{address}");
    if std::env::var_os("VANISH_MEASURE_STATS").is_some() {
        // A pipe from the harness. No timer or logging in the measured window.
        let fake = fake.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lines() {
                if line.as_deref().ok() != Some("sample") {
                    break;
                }
                println!("workload {}", fake.workload());
            }
        });
    }
    if streaming > 0 {
        let fake = fake.clone();
        tokio::spawn(async move {
            let mut beat = tokio::time::interval(Duration::from_millis(1000 / pieces));
            let mut count = 0_u64;
            loop {
                beat.tick().await;
                count += 1;
                if pieces == 1 {
                    println!("sent {}", UNIX_EPOCH.elapsed().unwrap().as_micros());
                }
                fake.write("some words ");
                if pieces > 1 && count.is_multiple_of(pieces) {
                    fake.touch(i64::try_from(count / pieces).unwrap());
                }
            }
        });
    }
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        let fake = fake.clone();
        tokio::spawn(async move {
            if let Ok((request, socket)) = ws::accept(stream, ws::Compression::Deflate).await {
                let options = ServeOptions::from_query(request.query());
                vanish_rpc::serve(socket, fake, options, std::future::pending()).await;
            }
        });
    }
}

#[test]
fn a_resumed_startup_does_not_replace_the_seeded_messages() {
    let fake = Fake::new(10, 0, 1, Some(1));
    assert!(fake.chat("thread-0", None).is_some());
    assert!(fake.chat("thread-0", Some(0)).is_some());
    assert!(fake.chat("thread-0", Some(100)).is_none());
    assert_eq!(fake.workload()["afterSequence"], 100);
}

#[tokio::test]
async fn counts_only_deltas_sent_to_the_open_chat_and_reports_its_resume_cursor() {
    use vanish_rpc::{Acks, Client, ClientOptions};

    let fake = Arc::new(Fake::new(10, 3, 1, None));
    let (near, far) = tokio::io::duplex(1024 * 1024);
    let serve = fake.clone();
    let task = tokio::spawn(async move {
        let (request, socket) = ws::accept(far, ws::Compression::Deflate).await.unwrap();
        let options = ServeOptions::from_query(request.query());
        vanish_rpc::serve(socket, serve, options, std::future::pending()).await;
    });
    let client = Client::connect_over(near, "ws://test/ws", ClientOptions::default())
        .await
        .unwrap();
    let mut chat = client
        .subscribe(
            "orchestration.subscribeThread",
            &json!({ "threadId": "thread-0", "afterSequence": 91 }),
            Acks::Batched,
        )
        .await
        .unwrap();
    for kind in ["snapshot", "synchronized"] {
        let item = chat.next().await.unwrap().unwrap();
        assert_eq!(fixture(item.get())["kind"], kind);
    }
    assert_eq!(fake.workload()["delivered"], json!([0, 0, 0]));
    fake.write("words ");
    let item = chat.next().await.unwrap().unwrap();
    assert_eq!(fixture(item.get())["kind"], "text-delta");
    assert_eq!(
        fake.workload(),
        json!({ "afterSequence": 91, "piecesPerWriter": 1, "delivered": [1, 0, 0] })
    );
    task.abort();
}
