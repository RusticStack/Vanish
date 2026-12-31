//! The client against a fake Vanish server, for what a real one cannot show: the quiet background
//! connection, counted in wake-ups and frames, and measurements under load. The server's payloads
//! are recordings (tests/fixtures).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use vanish_contracts::VcsStatusSubscriptionInput;
use vanish_contracts::methods::SubscribeVcsStatus;
use vanish_rpc::{Exit, Json, Request, ServeOptions, Service, Sink, ws};

use crate::{
    Attention, ChatKey, Client, Feed, FeedEvent, Mode, Options, Phase, Quiet, ServerKey,
    ServerTarget, SyncStatus, Wake,
};

const ATTENTION: &str = "orchestration.subscribeAttention";
const SHELL: &str = "orchestration.subscribeShell";
const THREAD: &str = "orchestration.subscribeThread";
const CONFIG: &str = "subscribeServerConfig";
const PROBE: &str = "server.probe";
const ACTIVITY: &str = "server.reportClientActivity";
const FOLDER: &str = "subscribeVcsStatus";
const DISPATCH: &str = "orchestration.dispatchCommand";

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn raw(value: &Value) -> Json {
    serde_json::value::to_raw_value(value).unwrap()
}

/// Server messages are only ever what a test asks for.
#[derive(Debug, Clone)]
enum Push {
    Attention(Value),
    Thread(Value),
    Config(Value),
    Viewer(preview::ToViewer),
}

struct Fake {
    config: Value,
    probe_has_id: bool,
    sequence: u64,
    config_gate: Option<Arc<tokio::sync::Notify>>,
    observed: Option<std::sync::mpsc::Sender<(String, Value)>>,
    projects: Vec<Value>,
    rows: Vec<Value>,
    /// What the list missed since the sequence it asks from.
    since: Vec<Value>,
    projection: Value,
    requests: Mutex<Vec<(String, Value)>>,
    dispatched: Option<std::sync::mpsc::Sender<()>>,
    hold_reply: bool,
    shell_gate: Option<(std::sync::mpsc::Sender<()>, tokio::sync::Notify)>,
    active: Mutex<Vec<String>>,
    push: broadcast::Sender<Push>,
    /// Socket reads that carried data, which is what a phone's radio would have sent.
    received: AtomicUsize,
    sent: AtomicUsize,
}

impl Fake {
    fn new(threads: usize, projection: Value) -> Self {
        let project = fixture(include_str!("../tests/fixtures/project-shell.json"));
        let row = fixture(include_str!("../tests/fixtures/thread-shell.json"));
        let mut rows: Vec<Value> = (1..threads)
            .map(|index| {
                let mut row = row.clone();
                row["id"] = format!("thread-{index}").into();
                row
            })
            .collect();
        let mut first = row;
        first["id"] = projection["thread"]["id"].clone();
        rows.insert(0, first);
        Self {
            config: fixture(include_str!("../tests/fixtures/server-config.json")),
            probe_has_id: true,
            sequence: 100,
            config_gate: None,
            observed: None,
            projects: vec![project],
            rows,
            since: Vec::new(),
            projection,
            requests: Mutex::default(),
            dispatched: None,
            hold_reply: false,
            shell_gate: None,
            active: Mutex::default(),
            push: broadcast::Sender::new(1024),
            received: AtomicUsize::new(0),
            sent: AtomicUsize::new(0),
        }
    }

    fn small() -> Self {
        Self::new(
            3,
            fixture(include_str!("../tests/fixtures/thread-projection.json")),
        )
    }

    fn thread_id(&self) -> String {
        self.projection["thread"]["id"].as_str().unwrap().to_owned()
    }

    fn active(&self) -> Vec<String> {
        let mut tags = self.active.lock().unwrap().clone();
        tags.sort();
        tags
    }

    fn requests(&self) -> Vec<(String, Value)> {
        self.requests.lock().unwrap().clone()
    }

    fn take_requests(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.requests.lock().unwrap())
    }

    fn frames(&self) -> (usize, usize) {
        (
            self.received.load(Ordering::SeqCst),
            self.sent.load(Ordering::SeqCst),
        )
    }
}

struct Running<'a>(&'a Fake, String);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().unwrap();
        if let Some(index) = active.iter().position(|tag| *tag == self.1) {
            active.remove(index);
        }
    }
}

impl Service for Fake {
    async fn call(self: Arc<Self>, request: Request, mut sink: Sink) -> Exit {
        let payload: Value = serde_json::from_str(request.payload.get()).unwrap();
        self.requests
            .lock()
            .unwrap()
            .push((request.tag.clone(), payload.clone()));
        if let Some(observed) = &self.observed {
            let _ = observed.send((request.tag.clone(), payload.clone()));
        }
        if request.tag == CONFIG
            && let Some(gate) = &self.config_gate
        {
            gate.notified().await;
        }
        if request.tag == PROBE {
            if self.probe_has_id {
                return Exit::success(
                    &json!({"environmentId": self.config["environment"]["environmentId"]}),
                );
            }
            return Exit::success(&json!({}));
        }
        if let Some(exit) = transfers::answer(&request.tag) {
            return exit;
        }
        if request.tag == SHELL
            && let Some((heard, resume)) = &self.shell_gate
        {
            let _ = heard.send(());
            resume.notified().await;
        }
        if request.tag == DISPATCH {
            if let Some(sent) = &self.dispatched {
                let _ = sent.send(());
            }
            if self.hold_reply {
                return std::future::pending().await;
            }
            return Exit::success(&json!({ "sequence": 102 }));
        }
        if request.tag == skills::REFRESH {
            return Exit::success(&skills::answer(&self.config, &payload));
        }
        let mut pushes = self.push.subscribe();
        let first = match request.tag.as_str() {
            CONFIG => vec![json!({ "version": 1, "type": "snapshot", "config": self.config })],
            SHELL if payload["afterSequence"].is_u64() => {
                let marker = json!({ "kind": "synchronized" });
                self.since.iter().cloned().chain([marker]).collect()
            }
            SHELL => vec![
                json!({ "kind": "snapshot", "snapshot": {
                    "schemaVersion": 2, "snapshotSequence": self.sequence, "projects": self.projects,
                    "threads": self.rows, "archivedThreads": [],
                }}),
                json!({ "kind": "synchronized" }),
            ],
            THREAD if payload["afterSequence"].is_u64() => vec![json!({ "kind": "synchronized" })],
            THREAD => vec![
                json!({ "kind": "snapshot", "snapshotSequence": 100,
                        "projection": self.projection }),
                json!({ "kind": "synchronized" }),
            ],
            ATTENTION => vec![json!({ "kind": "synchronized", "sequence": self.sequence })],
            FOLDER => Vec::new(),
            _ => return Exit::die("Unknown request tag"),
        };
        self.active.lock().unwrap().push(request.tag.clone());
        let _running = Running(&self, request.tag.clone());
        for item in first {
            if sink.send(&[raw(&item)]).await.is_err() {
                return Exit::void();
            }
        }
        loop {
            let item = match pushes.recv().await {
                Ok(Push::Attention(item)) if request.tag == ATTENTION => item,
                Ok(Push::Thread(item)) if request.tag == THREAD => item,
                Ok(Push::Config(item)) if request.tag == CONFIG => item,
                Ok(_) => continue,
                Err(_) => return Exit::void(),
            };
            if sink.send(&[raw(&item)]).await.is_err() {
                return Exit::void();
            }
        }
    }
}

struct Counted {
    stream: TcpStream,
    fake: Arc<Fake>,
}

impl AsyncRead for Counted {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buffer.filled().len();
        let polled = Pin::new(&mut self.stream).poll_read(context, buffer);
        if buffer.filled().len() > before {
            self.fake.received.fetch_add(1, Ordering::SeqCst);
        }
        polled
    }
}

impl AsyncWrite for Counted {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let polled = Pin::new(&mut self.stream).poll_write(context, data);
        if matches!(polled, Poll::Ready(Ok(_))) {
            self.fake.sent.fetch_add(1, Ordering::SeqCst);
        }
        polled
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(context)
    }
}

/// The fake on its own runtime, heartbeats as the client asks for them.
struct Host {
    address: SocketAddr,
    destination: Arc<Mutex<Arc<Fake>>>,
    _runtime: tokio::runtime::Runtime,
}

impl Host {
    /// Future sockets through the same address now reach a different server.
    fn repoint(&self, server: &Arc<Fake>) {
        *self.destination.lock().unwrap() = server.clone();
    }
}

fn host(fake: &Arc<Fake>) -> Host {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let address = listener.local_addr().unwrap();
    let destination = Arc::new(Mutex::new(fake.clone()));
    let next = destination.clone();
    runtime.spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let fake = next.lock().unwrap().clone();
            tokio::spawn(async move {
                if transfers::is_plain(&stream).await {
                    return transfers::serve(stream).await;
                }
                let stream = Counted {
                    stream,
                    fake: fake.clone(),
                };
                let Ok((request, socket)) = ws::accept(stream, ws::Compression::Deflate).await
                else {
                    return;
                };
                if [preview::PATH, device::PATH]
                    .iter()
                    .any(|path| request.target.starts_with(path))
                {
                    return preview::serve(&request.target, socket, &fake).await;
                }
                assert!(
                    request.header("x-vanish-app").is_some(),
                    "every client names itself"
                );
                let options = ServeOptions::from_query(request.query());
                vanish_rpc::serve(socket, fake, options, std::future::pending()).await;
            });
        }
    });
    Host {
        address,
        destination,
        _runtime: runtime,
    }
}

fn server_key() -> ServerKey {
    ServerKey::new("fake")
}

fn target(address: SocketAddr) -> ServerTarget {
    ServerTarget::new(server_key(), "Fake PC", format!("ws://{address}"))
}

/// Waits for a state that stays: one that lasts a moment can pass between two looks. The limit
/// leaves room for a few attempts to connect that a busy computer lets run out.
fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What a feed brings until it is over.
fn events<T>(mut feed: Feed<T>) -> Vec<FeedEvent<T>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let all = async {
        let mut events = Vec::new();
        while let Some(event) = feed.next().await {
            events.push(event);
        }
        events
    };
    runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(120), all).await })
        .expect("the feed ends")
}

fn phase(client: &Client) -> Option<Phase> {
    client.connection(&server_key()).map(|status| status.phase)
}

fn settle() {
    std::thread::sleep(Duration::from_millis(700));
}

fn quiet(keep_alive: Duration) -> Mode {
    Mode::Background(Quiet {
        keep_alive,
        retry: vec![Duration::from_secs(1)],
    })
}

fn attention(sequence: u64) -> Push {
    Push::Attention(json!({
        "kind": "attention", "sequence": sequence, "threadId": "thread-1",
        "title": "A chat", "attention": "approval", "text": "Write a file?",
    }))
}

#[test]
fn in_the_background_only_the_keep_alive_wakes_the_client() {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.set_mode(quiet(Duration::from_secs(60)));
    client.add_server(target(host.address));
    until("the quiet subscription", || {
        fake.active() == [ATTENTION] && phase(&client) == Some(Phase::Connected)
    });
    settle();
    let _ = client.take_changes();

    // Longer than every timer the foreground has: nothing may happen at all.
    let (wakeups, frames) = (client.wakeups(), fake.frames());
    std::thread::sleep(Duration::from_secs(12));
    assert_eq!(client.wakeups() - wakeups, 0, "the client thread slept");
    assert_eq!(fake.frames(), frames, "nothing crossed the network");
    assert_eq!(
        fake.requests()
            .iter()
            .map(|(tag, _)| tag.as_str())
            .collect::<Vec<_>>(),
        [PROBE, ATTENTION]
    );
    // What waits while the user is at a computer stays with the server.
    assert_eq!(fake.requests()[1].1["whileAway"], true);

    fake.push.send(attention(101)).unwrap();
    let mut notices = Vec::new();
    until("the notification", || {
        notices.extend(client.take_changes().notifications);
        !notices.is_empty()
    });
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].attention, Attention::Approval);
    assert_eq!(&*notices[0].thread, "thread-1");
    // Answered elsewhere: the server takes it back.
    fake.push
        .send(Push::Attention(json!({
            "kind": "attention", "sequence": 102, "threadId": "thread-1", "title": "A chat",
            "attention": "cleared", "text": "", "clears": 101,
        })))
        .unwrap();
    until("the withdrawal", || {
        notices.extend(client.take_changes().notifications);
        notices.len() == 2
    });
    assert_eq!(
        (notices[1].attention, notices[1].clears),
        (Attention::Cleared, Some(101))
    );

    // A short keep-alive is all there is to see, and the stream resumes after what arrived.
    settle();
    fake.take_requests();
    client.set_mode(quiet(Duration::from_secs(1)));
    until("the new quiet connection", || {
        fake.requests().len() >= 2 && fake.active() == [ATTENTION]
    });
    settle();
    assert_eq!(fake.requests()[1].1["afterSequence"], 102);
    let (wakeups, (received, sent)) = (client.wakeups(), fake.frames());
    std::thread::sleep(Duration::from_secs(6));
    let pings = fake.frames().0 - received;
    let woke = client.wakeups() - wakeups;
    println!("6 s at a 1 s keep-alive: {pings} pings, {woke} wake-ups");
    assert!((4..=7).contains(&pings), "{pings} pings");
    assert_eq!(fake.frames().1 - sent, pings, "one answer each");
    // One ping may straddle either end of the window.
    assert!(
        woke <= (pings as u64 + 1) * 4,
        "{woke} wake-ups for {pings} pings"
    );
    assert_eq!(fake.requests().len(), 2);
}

#[test]
fn a_parked_phone_ignores_network_wakes_and_resumes_both_lists() {
    let a = Arc::new(Fake::small());
    let b = Arc::new(Fake::small());
    let east = host(&a);
    let west = host(&b);
    let (wake, changes) = std::sync::mpsc::channel();
    let client = Client::start(Options {
        on_changes: Box::new(move || {
            let _ = wake.send(());
        }),
        ..Options::default()
    })
    .unwrap();
    client.set_mode(Mode::Parked);
    client.set_alerts(true);
    for (name, address) in [("east", east.address), ("west", west.address)] {
        client.add_server(ServerTarget::new(
            ServerKey::new(name),
            name,
            format!("ws://{address}"),
        ));
    }
    let wait = |phase: Phase, generation, list: bool| {
        loop {
            let servers = client.servers();
            if servers.len() == 2
                && servers.iter().all(|server| {
                    server.connection.phase == phase
                        && server.connection.generation == generation
                        && (!list || server.chats.status == SyncStatus::Live)
                })
            {
                return;
            }
            changes.recv_timeout(Duration::from_secs(30)).unwrap();
            let _ = client.take_changes();
        }
    };
    let parked_hour = |cursor| {
        client.wake(Wake::Online);
        client.wake(Wake::Foreground);
        client.wake(Wake::NetworkChanged);
        client.retry(ServerKey::new("east"));
        client
            .answer(move |core| async move {
                tokio::time::pause();
                tokio::time::advance(Duration::from_secs(3600)).await;
                tokio::time::resume();
                assert!(!*core.attention.borrow());
                core.with(|state| {
                    for server in state.servers.values() {
                        assert!(server.session.borrow().is_none());
                        assert_eq!(server.connection.phase, Phase::Offline);
                        assert!(server.connection.retry_at.is_none());
                        assert_eq!(server.attention_cursor, cursor);
                        assert!(matches!(
                            &*server.commands.borrow(),
                            crate::core::CommandSession::Unavailable
                        ));
                    }
                });
                Ok(())
            })
            .wait()
            .unwrap();
    };
    wait(Phase::Offline, 0, false);
    parked_hour(None);
    assert_eq!((a.frames(), b.frames()), ((0, 0), (0, 0)));
    client.set_alerts(false);
    client.answer(|_| async { Ok(()) }).wait().unwrap();
    client.set_mode(Mode::Foreground);
    wait(Phase::Connected, 1, true);
    client.set_mode(Mode::Parked);
    wait(Phase::Offline, 1, false);
    parked_hour(None);
    for fake in [&a, &b] {
        assert_eq!(
            fake.requests()
                .iter()
                .filter(|(tag, _)| tag == CONFIG)
                .count(),
            1
        );
        assert!(!fake.requests().iter().any(|(tag, _)| tag == ATTENTION));
    }
    client.set_mode(Mode::Foreground);
    wait(Phase::Connected, 2, true);
    for fake in [&a, &b] {
        let requests = fake.requests();
        let resumed = requests.iter().rfind(|(tag, _)| tag == SHELL).unwrap();
        assert_eq!(resumed.1["afterSequence"], 100);
    }

    // Permission can also go away while an alert socket is waiting for the network.
    client.set_mode(Mode::Background(Quiet::default()));
    wait(Phase::Connected, 3, false);
    client.wake(Wake::Offline);
    wait(Phase::Offline, 3, false);
    client.set_mode(Mode::Parked);
    parked_hour(Some(100));
    client.set_mode(Mode::Foreground);
    wait(Phase::Connected, 4, true);
}

#[test]
fn without_a_network_nothing_runs() {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.set_mode(quiet(Duration::from_secs(1)));
    client.add_server(target(host.address));
    until("the quiet subscription", || fake.active() == [ATTENTION]);
    client.wake(Wake::Offline);
    until("offline", || {
        phase(&client) == Some(Phase::Offline) && fake.active().is_empty()
    });
    settle();
    let (wakeups, frames) = (client.wakeups(), fake.frames());
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(client.wakeups() - wakeups, 0);
    assert_eq!(fake.frames(), frames);
    client.wake(Wake::Online);
    until("the network is back", || fake.active() == [ATTENTION]);
}

#[test]
fn alerts_can_come_while_the_app_is_in_front() {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    until("the list", || fake.active() == [SHELL, CONFIG]);
    client.set_alerts(true);
    until("the alerts", || {
        fake.active().iter().any(|open| open == ATTENTION)
    });
    fake.push.send(attention(101)).unwrap();
    let mut notices = Vec::new();
    until("the alert", || {
        notices.extend(client.take_changes().notifications);
        !notices.is_empty()
    });
    client.set_alerts(false);
    until("no more alerts", || fake.active() == [SHELL, CONFIG]);
}

#[test]
fn servers_hear_who_looks_at_what() {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    let reports = || {
        let mut reports = fake.requests();
        reports.retain(|(tag, _)| tag == ACTIVITY);
        reports
    };
    let says = |what: &str, wanted: &Value| {
        until(what, || {
            reports().last().is_some_and(|(_, said)| {
                wanted
                    .as_object()
                    .unwrap()
                    .iter()
                    .all(|(key, value)| said[key] == *value)
            })
        });
    };
    let watch = |folder: &str, remote: bool| {
        let input = VcsStatusSubscriptionInput {
            cwd: folder.to_owned(),
            include_remote: Some(remote),
            omit_working_tree_files: None,
        };
        client.watch::<SubscribeVcsStatus>(server_key(), &input)
    };
    says(
        "the first report",
        &json!({ "visible": true, "focused": true, "scopes": [] }),
    );
    let idle = reports()[0].1["idleMs"].as_f64().unwrap();
    assert!(idle < 60_000.0, "just opened, so somebody is there: {idle}");

    let _local = watch("/only-local", false);
    let seen = watch("/seen", true);
    let looks = json!({ "scopes": [{ "type": "vcs-status", "cwd": "/seen" }] });
    says("the folder", &looks);
    client.set_focused(false);
    says(
        "another app in front",
        &json!({ "focused": false, "recentlyInteracted": true }),
    );
    drop(seen);
    says("no folder", &json!({ "scopes": [] }));
    let edits = |editing| {
        let chat = ChatKey::new(server_key(), "thread:one");
        client.set_editing(chat, "run:one".into(), editing);
    };
    edits(true);
    let edited = json!([{ "threadId": "thread:one", "runId": "run:one" }]);
    says("the edited message", &json!({ "editedMessages": edited }));

    client.set_mode(Mode::Minimized);
    says(
        "the hidden window",
        &json!({ "visible": false, "recentlyInteracted": false, "editedMessages": edited }),
    );
    let last = reports().len();
    client.set_focused(true);
    let _hidden = watch("/hidden", true);
    settle();
    assert_eq!(reports().len(), last, "a hidden window says nothing more");
    edits(false);
    says("the end of the edit", &json!({ "editedMessages": null }));
}

/// A port that hangs up on everyone, counting them.
fn refusing() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            seen.fetch_add(1, Ordering::SeqCst);
            drop(stream);
        }
    });
    (address, count)
}

#[test]
fn reconnects_pause_as_the_platform_says() {
    let (address, attempts) = refusing();
    let client = Client::start(Options::default()).unwrap();
    client.set_mode(Mode::Background(Quiet {
        keep_alive: Duration::from_secs(60),
        retry: vec![Duration::from_millis(300), Duration::from_secs(3600)],
    }));
    client.add_server(target(address));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    let wakeups = client.wakeups();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(client.wakeups() - wakeups, 0);
    client.wake(Wake::NetworkChanged);
    until("another attempt", || attempts.load(Ordering::SeqCst) == 3);

    // With no pauses the client waits to be told.
    client.set_mode(Mode::Background(Quiet {
        keep_alive: Duration::from_secs(60),
        retry: Vec::new(),
    }));
    settle();
    let (seen, wakeups) = (attempts.load(Ordering::SeqCst), client.wakeups());
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(attempts.load(Ordering::SeqCst), seen);
    assert_eq!(client.wakeups() - wakeups, 0);
}

#[test]
fn coming_back_catches_up_once() {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    let chat = ChatKey::new(server_key(), fake.thread_id());
    client.open_chat(chat.clone());
    let live = |client: &Client| {
        client
            .server(&server_key())
            .is_some_and(|server| server.chats.status == SyncStatus::Live)
            && client
                .chat(&chat)
                .is_some_and(|chat| chat.status == SyncStatus::Live)
    };
    until("everything live", || live(&client));
    assert_eq!(fake.active(), [SHELL, THREAD, CONFIG]);

    client.set_mode(Mode::Minimized);
    until("only the lists and notifications", || {
        fake.active() == [ATTENTION, SHELL]
    });
    until("the chat to stop being confirmed", || {
        client.chat(&chat).unwrap().status == SyncStatus::Cached
    });
    assert!(
        client.chat(&chat).unwrap().data.is_some(),
        "still on screen"
    );

    client.set_mode(quiet(Duration::from_secs(60)));
    until("only notifications", || {
        fake.active() == [ATTENTION]
            && client.server(&server_key()).unwrap().chats.status == SyncStatus::Cached
    });
    settle();
    fake.take_requests();

    client.set_mode(Mode::Foreground);
    until("everything live again", || live(&client));
    settle();
    assert_eq!(fake.active(), [SHELL, THREAD, CONFIG]);
    let asked = fake.requests();
    for method in [SHELL, THREAD] {
        let inputs: Vec<&Value> = asked
            .iter()
            .filter(|(tag, _)| tag == method)
            .map(|(_, input)| input)
            .collect();
        assert_eq!(inputs.len(), 1, "{method} once");
        assert_eq!(
            inputs[0]["afterSequence"], 100,
            "{method} from where it was"
        );
    }
    assert_eq!(asked.iter().filter(|(tag, _)| tag == CONFIG).count(), 1);
}

#[test]
fn a_server_that_moves_keeps_its_list_and_connects_at_the_new_address() {
    let fake = Arc::new(Fake::small());
    let first = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(ServerTarget::new(server_key(), "Fake PC", ""));
    settle();
    assert_eq!(phase(&client), Some(Phase::Available), "no address yet");

    client.move_server(server_key(), format!("ws://{}", first.address));
    let live = || {
        phase(&client) == Some(Phase::Connected)
            && client.server(&server_key()).unwrap().chats.status == SyncStatus::Live
    };
    until("the list", live);
    fake.take_requests();

    let second = host(&fake);
    drop(first);
    client.move_server(server_key(), format!("ws://{}", second.address));
    until("the list from the new address", || {
        let kept = client.server(&server_key()).unwrap().chats.threads.len();
        assert_eq!(kept, 3);
        fake.requests().iter().any(|(tag, _)| tag == SHELL) && live()
    });
    let asked = fake.take_requests();
    let list = asked.iter().find(|(tag, _)| tag == SHELL).unwrap();
    assert_eq!(list.1["afterSequence"], 100, "from where it was");
}

mod device;
mod display_cache;
mod identity;
mod later;
mod measure;
mod preview;
mod skills;
mod transfers;
