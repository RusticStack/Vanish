//! The terminal service against a fake PTY: what a client or an agent can see of it.
// Clippy allows these in tests, but not in their helper functions.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc;
use vanish_terminal::pty::{
    PtyOutput, PtyProcess, PtySignal, PtySpawn, PtySpawner, Spawned, WriteFuture,
};
use vanish_terminal::types::*;
use vanish_terminal::{Host, HostFuture, Options, OutputStream, TerminalError, TerminalManager};

/// No real process has such an id, so the process checks find nothing.
const FIRST_PID: u32 = 4_000_000_000;

#[derive(Debug, Default)]
struct FakeProcess {
    pid: u32,
    writes: Mutex<Vec<Vec<u8>>>,
    resizes: Mutex<Vec<(u16, u16)>>,
    signals: Mutex<Vec<PtySignal>>,
    output: Mutex<Option<mpsc::Sender<PtyOutput>>>,
    canonical: Mutex<Option<bool>>,
    ignores: Mutex<Vec<PtySignal>>,
}

impl FakeProcess {
    async fn emit(&self, data: &str) {
        let sender = self.output.lock().unwrap().clone().unwrap();
        sender
            .send(PtyOutput::Data(data.as_bytes().to_vec()))
            .await
            .unwrap();
    }

    fn exit(&self, code: i32) {
        if let Some(sender) = self.output.lock().unwrap().take() {
            sender
                .try_send(PtyOutput::Exit {
                    code: Some(code),
                    signal: None,
                })
                .unwrap();
        }
    }

    fn written(&self) -> String {
        String::from_utf8(self.writes.lock().unwrap().concat()).unwrap()
    }
}

#[derive(Debug)]
struct Handle(Arc<FakeProcess>);

impl PtyProcess for Handle {
    fn pid(&self) -> u32 {
        self.0.pid
    }

    fn write(&self, data: Vec<u8>) -> WriteFuture<'_> {
        self.0.writes.lock().unwrap().push(data);
        Box::pin(async { Ok(()) })
    }

    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        self.0.resizes.lock().unwrap().push((cols, rows));
        Ok(())
    }

    fn signal(&self, signal: PtySignal) -> io::Result<()> {
        self.0.signals.lock().unwrap().push(signal);
        if !self.0.ignores.lock().unwrap().contains(&signal) {
            self.0.exit(1);
        }
        Ok(())
    }

    fn canonical_input(&self) -> Option<bool> {
        *self.0.canonical.lock().unwrap()
    }
}

#[derive(Default)]
struct Fake {
    processes: Mutex<Vec<Arc<FakeProcess>>>,
    spawns: Mutex<Vec<PtySpawn>>,
    failures: Mutex<VecDeque<io::ErrorKind>>,
    next: AtomicU32,
    canonical: Mutex<Option<bool>>,
    ignores: Mutex<Vec<PtySignal>>,
}

impl Fake {
    fn process(&self, at: usize) -> Arc<FakeProcess> {
        Arc::clone(&self.processes.lock().unwrap()[at])
    }

    fn count(&self) -> usize {
        self.processes.lock().unwrap().len()
    }
}

struct Spawner(Arc<Fake>);

impl PtySpawner for Spawner {
    fn spawn(&self, request: PtySpawn) -> io::Result<Spawned> {
        self.0.spawns.lock().unwrap().push(request);
        if let Some(kind) = self.0.failures.lock().unwrap().pop_front() {
            return Err(kind.into());
        }
        let (sender, output) = mpsc::channel(64);
        let process = Arc::new(FakeProcess {
            pid: FIRST_PID + self.0.next.fetch_add(1, Ordering::Relaxed),
            output: Mutex::new(Some(sender)),
            canonical: Mutex::new(*self.0.canonical.lock().unwrap()),
            ignores: Mutex::new(self.0.ignores.lock().unwrap().clone()),
            ..FakeProcess::default()
        });
        self.0.processes.lock().unwrap().push(Arc::clone(&process));
        Ok(Spawned {
            process: Arc::new(Handle(process)),
            output,
        })
    }
}

struct Fixture {
    manager: TerminalManager,
    fake: Arc<Fake>,
    directory: tempfile::TempDir,
}

fn fixture_with(change: impl FnOnce(&mut Options)) -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let mut options = Options::new(directory.path().join("logs"));
    options.spawner = Arc::new(Spawner(Arc::clone(&fake)));
    options.kill_grace = Duration::from_millis(20);
    change(&mut options);
    Fixture {
        manager: TerminalManager::start(options).unwrap(),
        fake,
        directory,
    }
}

fn fixture() -> Fixture {
    fixture_with(|_| {})
}

impl Fixture {
    fn cwd(&self) -> String {
        self.directory.path().to_string_lossy().into_owned()
    }

    fn open_input(&self, terminal: &str) -> OpenInput {
        OpenInput {
            thread_id: "thread-1".into(),
            terminal_id: terminal.into(),
            cwd: self.cwd(),
            cols: Some(100),
            rows: Some(24),
            ..OpenInput::default()
        }
    }

    async fn open(&self) -> Snapshot {
        self.manager.open(self.open_input("term-1")).await.unwrap()
    }

    async fn attach(&self, viewer: &str, cols: u16, rows: u16) -> OutputStream {
        let input = AttachInput {
            observe: observe_input(),
            cwd: Some(self.cwd()),
            cols: Some(cols),
            rows: Some(rows),
            ..AttachInput::default()
        };
        self.manager.attach(input, viewer).await.unwrap()
    }
}

fn session() -> SessionInput {
    SessionInput {
        thread_id: "thread-1".into(),
        terminal_id: "term-1".into(),
    }
}

fn observe_input() -> ObserveInput {
    ObserveInput {
        thread_id: "thread-1".into(),
        terminal_id: "term-1".into(),
        ..ObserveInput::default()
    }
}

fn write(data: &str) -> WriteInput {
    WriteInput {
        thread_id: "thread-1".into(),
        terminal_id: "term-1".into(),
        data: data.into(),
        ..WriteInput::default()
    }
}

/// Reads the stream until `done` matches, returning everything read.
async fn until(stream: &mut OutputStream, done: impl Fn(&AttachEvent) -> bool) -> Vec<AttachEvent> {
    let mut seen = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let batch = stream.next().await.unwrap();
            let found = batch.iter().any(&done);
            seen.extend(batch);
            if found {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out; saw {seen:?}"));
    seen
}

fn output_of(events: &[AttachEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            AttachEvent::Event(Event {
                body: EventBody::Output { data },
                ..
            }) => Some(data.to_string()),
            _ => None,
        })
        .collect()
}

fn output_contains(needle: &'static str) -> impl Fn(&AttachEvent) -> bool {
    move |e| output_of(std::slice::from_ref(e)).contains(needle)
}

fn snapshot_of(event: &AttachEvent) -> Option<&Snapshot> {
    match event {
        AttachEvent::Snapshot { snapshot, .. } => Some(snapshot),
        AttachEvent::Event(_) => None,
    }
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[tokio::test]
async fn streams_output_and_exit() {
    let f = fixture();
    let snapshot = f.open().await;
    assert_eq!(snapshot.status, Status::Running);
    assert_eq!(snapshot.pid, Some(FIRST_PID));
    assert_eq!(snapshot.label, "Terminal 1");
    let mut stream = f.attach("a", 100, 24).await;
    let process = f.fake.process(0);
    process.emit("one\n\x1b[6n").await;
    process.emit("two\n").await;
    let events = until(&mut stream, output_contains("two")).await;
    // Live output is what the program wrote; the history drops the query.
    assert_eq!(output_of(&events), "one\n\x1b[6ntwo\n");
    assert_eq!(f.open().await.history, "one\ntwo\n");

    process.exit(3);
    let events = until(&mut stream, |e| {
        matches!(
            e,
            AttachEvent::Event(Event {
                body: EventBody::Exited { .. },
                ..
            })
        )
    })
    .await;
    assert!(events.iter().any(|e| matches!(
        e,
        AttachEvent::Event(Event {
            body: EventBody::Exited {
                exit_code: Some(3),
                exit_signal: None
            },
            ..
        })
    )));
    let listed = f.manager.list_metadata();
    assert_eq!(listed[0].status, Status::Exited);
    assert_eq!(listed[0].pid, None);
    // Typing into an exited terminal is ignored; opening it again starts afresh.
    f.manager.write(write("x"), None).await.unwrap();
    let reopened = f.open().await;
    assert_eq!(reopened.status, Status::Running);
    assert_eq!(reopened.history, "");
    f.manager.shutdown().await;
}

#[tokio::test]
async fn falls_back_to_the_next_shell_and_reports_a_total_failure() {
    let f = fixture();
    f.fake
        .failures
        .lock()
        .unwrap()
        .push_back(io::ErrorKind::NotFound);
    assert_eq!(f.open().await.status, Status::Running);
    let programs: Vec<String> = f
        .fake
        .spawns
        .lock()
        .unwrap()
        .iter()
        .map(|s| s.program.clone())
        .collect();
    assert_eq!(programs.len(), 2);
    assert_ne!(programs[0], programs[1]);

    f.fake
        .failures
        .lock()
        .unwrap()
        .extend([io::ErrorKind::NotFound; 16]);
    let failed = f.manager.open(f.open_input("term-2")).await.unwrap();
    assert_eq!(failed.status, Status::Error);
    let message = failed.error.unwrap();
    assert!(
        message.starts_with("Failed to spawn PTY process with terminal-manager. Tried shells: "),
        "{message}"
    );
    let not_running = f
        .manager
        .write(
            WriteInput {
                terminal_id: "term-2".into(),
                ..write("x")
            },
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(not_running, TerminalError::NotRunning { .. }));
    f.manager.shutdown().await;
}

#[tokio::test]
async fn reports_bad_folders_and_unknown_terminals() {
    let f = fixture();
    let mut input = f.open_input("term-1");
    input.cwd = f
        .directory
        .path()
        .join("gone")
        .to_string_lossy()
        .into_owned();
    let error = f.manager.open(input.clone()).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "Terminal folder does not exist: {}. Restore the folder at this path before retrying.",
            input.cwd
        )
    );
    let file = f.directory.path().join("file");
    std::fs::write(&file, "").unwrap();
    input.cwd = file.to_string_lossy().into_owned();
    let error = f.manager.open(input).await.unwrap_err();
    assert!(matches!(error, TerminalError::CwdNotDirectory { .. }));
    assert_eq!(
        f.manager
            .write(write("x"), None)
            .await
            .unwrap_err()
            .to_string(),
        "Unknown terminal thread: thread-1, terminal: term-1"
    );
    let conditional = WriteInput {
        expected_pid: Some(1),
        ..write("x")
    };
    assert!(matches!(
        f.manager.write(conditional, None).await,
        Err(TerminalError::ProcessChanged)
    ));
}

#[tokio::test]
async fn split_pastes_arrive_unmixed() {
    let f = fixture();
    f.open().await;
    let paste = |data: &str, phase| WriteInput {
        bracketed_paste: Some(phase),
        ..write(data)
    };
    let a = Some("a");
    let refused = |result: Result<(), TerminalError>, reason: &str| {
        let error = result.unwrap_err();
        let source = std::error::Error::source(&error).unwrap().to_string();
        assert_eq!(source, reason);
    };
    refused(
        f.manager.write(paste("x", Phase::Start), a).await,
        "Missing start of bracketed paste",
    );
    f.manager
        .write(paste("\x1b[200~one", Phase::Start), a)
        .await
        .unwrap();
    let manager = f.manager.clone();
    let other = tokio::spawn(async move { manager.write(write("other"), Some("b")).await });
    f.manager
        .write(paste("two", Phase::Continue), a)
        .await
        .unwrap();
    refused(
        f.manager.write(paste("three", Phase::End), a).await,
        "Missing end of bracketed paste",
    );
    refused(
        f.manager
            .write(paste("x", Phase::Continue), Some("b"))
            .await,
        "Split terminal write is no longer active",
    );
    assert!(!other.is_finished());
    f.manager
        .write(paste("\x1b[201~", Phase::End), a)
        .await
        .unwrap();
    other.await.unwrap().unwrap();
    assert_eq!(f.fake.process(0).written(), "\x1b[200~onetwo\x1b[201~other");
    f.manager.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn closes_an_abandoned_paste_after_its_idle_time() {
    let f = fixture();
    f.open().await;
    let start = WriteInput {
        bracketed_paste: Some(Phase::Start),
        ..write("\x1b[200~half")
    };
    f.manager.write(start, Some("a")).await.unwrap();
    let began = tokio::time::Instant::now();
    f.manager.write(write("next"), None).await.unwrap();
    assert_eq!(began.elapsed().as_secs(), 15);
    assert_eq!(f.fake.process(0).written(), "\x1b[200~half\x1b[201~next");
}

#[tokio::test]
async fn holds_a_long_line_until_the_shell_reads_raw() {
    let f = fixture();
    *f.fake.canonical.lock().unwrap() = Some(true);
    f.open().await;
    let process = f.fake.process(0);
    // Short input goes through at once, so a startup prompt can be answered.
    f.manager.write(write("y\r"), None).await.unwrap();
    let long = format!("{}\r", "x".repeat(5000));
    let manager = f.manager.clone();
    let held = {
        let long = long.clone();
        tokio::spawn(async move { manager.write(write(&long), None).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(process.written(), "y\r");
    *process.canonical.lock().unwrap() = Some(false);
    process.emit("$ ").await;
    held.await.unwrap().unwrap();
    assert_eq!(process.written(), format!("y\r{long}"));
    f.manager.shutdown().await;
}

#[tokio::test]
async fn one_viewer_answers_queries_and_the_smallest_sets_the_size() {
    let f = fixture();
    let a = f.attach("a", 100, 30).await;
    let b = f.attach("b", 80, 40).await;
    let process = f.fake.process(0);
    let size = || *process.resizes.lock().unwrap().last().unwrap();
    assert_eq!(size(), (80, 30));
    let reply = |data: &str| WriteInput {
        reply: true,
        ..write(data)
    };
    f.manager.write(reply("A"), Some("a")).await.unwrap();
    f.manager.write(reply("B"), Some("b")).await.unwrap();
    f.manager.write(reply("?"), Some("nobody")).await.unwrap();
    assert_eq!(process.written(), "A");
    // A caller that is not attached cannot override those that are.
    let resize = |cols, rows| ResizeInput {
        thread_id: "thread-1".into(),
        terminal_id: "term-1".into(),
        cols,
        rows,
    };
    f.manager.resize(resize(200, 60), None).await.unwrap();
    assert_eq!(size(), (80, 30));
    f.manager.resize(resize(120, 50), Some("b")).await.unwrap();
    assert_eq!(size(), (100, 30));
    drop(a);
    eventually("the grid to grow", || size() == (120, 50)).await;
    f.manager.write(reply("B2"), Some("b")).await.unwrap();
    assert_eq!(process.written(), "AB2");
    drop(b);
    f.manager.shutdown().await;
}

#[tokio::test]
async fn a_viewer_that_falls_behind_gets_a_fresh_snapshot_and_missed_queries() {
    let f = fixture();
    let mut stream = f.attach("a", 80, 24).await;
    until(&mut stream, |e| snapshot_of(e).is_some()).await;
    let process = f.fake.process(0);
    let (sender, mut published) = mpsc::unbounded_channel();
    let _all = f.manager.subscribe(move |event| {
        if matches!(&event.body, EventBody::Output { data } if data.ends_with("end\n")) {
            let _ = sender.send(());
        }
    });
    // More than the 8 MiB a stream may queue, while nothing pulls.
    let line = format!("{}\n", "x".repeat(1023));
    for _ in 0..9 * 16 {
        process.emit(&line.repeat(64)).await;
    }
    process.emit("\x1b[6nend\n").await;
    published.recv().await.unwrap();
    let events = until(&mut stream, output_contains("\x1b[6n")).await;
    let snapshot = snapshot_of(&events[0]).unwrap();
    assert!(snapshot.history.ends_with("end\n"));
    assert!(!snapshot.history.contains('\x1b'));
    // The 5000 lines the history keeps.
    assert_eq!(snapshot.history.matches('\n').count(), 5000);
    assert_eq!(output_of(&events), "\x1b[6n");
    f.manager.shutdown().await;
}

#[tokio::test]
async fn a_reattaching_viewer_gets_only_what_it_missed() {
    let f = fixture();
    let mut stream = f.attach("a", 80, 24).await;
    let first = until(&mut stream, |e| snapshot_of(e).is_some()).await;
    let generation = snapshot_of(&first[0]).unwrap().session_generation.clone();
    let process = f.fake.process(0);
    process.emit("seen\n").await;
    let events = until(&mut stream, output_contains("seen")).await;
    let Some(AttachEvent::Event(Event {
        sequence: Some(after),
        ..
    })) = events.last()
    else {
        panic!("no output event");
    };
    let after = *after;
    drop(stream);
    process.emit("missed\n").await;
    eventually("the output", || {
        f.manager.list_metadata()[0].status == Status::Running
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let input = AttachInput {
        observe: ObserveInput {
            after_sequence: Some(after),
            session_generation: Some(generation),
            ..observe_input()
        },
        cwd: Some(f.cwd()),
        resume: true,
        ..AttachInput::default()
    };
    let mut again = f.manager.attach(input, "a").await.unwrap();
    let events = until(&mut again, |e| snapshot_of(e).is_some()).await;
    let snapshot = snapshot_of(&events[0]).unwrap();
    assert!(snapshot.incremental);
    assert_eq!(snapshot.history, "missed\n");
    f.manager.shutdown().await;
}

#[tokio::test]
async fn saves_restores_clears_and_deletes_history() {
    let f = fixture();
    f.open().await;
    let log = f
        .directory
        .path()
        .join("logs")
        .join("terminal_dGhyZWFkLTE.log");
    f.fake.process(0).emit("kept\n").await;
    eventually("the history file", || {
        std::fs::read_to_string(&log).is_ok_and(|s| s == "kept\n")
    })
    .await;
    let close = |delete_history| CloseInput {
        thread_id: "thread-1".into(),
        terminal_id: Some("term-1".into()),
        delete_history,
        expected_pid: None,
    };
    f.manager.close(close(false)).await;
    assert!(f.manager.list_metadata().is_empty());
    let first = f.fake.process(0);
    eventually("the kill", || !first.signals.lock().unwrap().is_empty()).await;
    // A client resuming a closed terminal is told so instead of reopening it.
    let resume = AttachInput {
        observe: observe_input(),
        cwd: Some(f.cwd()),
        resume: true,
        ..AttachInput::default()
    };
    let mut stream = f.manager.attach(resume, "a").await.unwrap();
    assert!(matches!(
        stream.next().await.unwrap()[..],
        [AttachEvent::Event(Event {
            body: EventBody::Closed,
            ..
        })]
    ));
    drop(stream);
    assert_eq!(f.fake.count(), 1);

    assert_eq!(f.open().await.history, "kept\n");
    let mut stream = f.attach("a", 100, 24).await;
    f.fake.process(1).emit("more\x1b]0;half").await;
    until(&mut stream, output_contains("half")).await;
    f.manager.clear(session()).await.unwrap();
    let events = until(&mut stream, |e| {
        matches!(
            e,
            AttachEvent::Event(Event {
                body: EventBody::Cleared { .. },
                ..
            })
        )
    })
    .await;
    assert!(matches!(
        events.last(),
        Some(AttachEvent::Event(Event {
            body: EventBody::Cleared {
                pending_control_sequence: Some(pending)
            },
            ..
        })) if pending == "\x1b]0;half"
    ));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "");
    f.manager.close(close(true)).await;
    assert!(!log.exists());
    f.manager.shutdown().await;
}

#[tokio::test]
async fn a_changed_folder_restarts_the_shell() {
    let f = fixture();
    f.open().await;
    f.fake.process(0).emit("old\n").await;
    let other = tempfile::tempdir().unwrap();
    let mut input = f.open_input("term-1");
    input.cwd = other.path().to_string_lossy().into_owned();
    let snapshot = f.manager.open(input).await.unwrap();
    assert_eq!(f.fake.count(), 2);
    assert_eq!(snapshot.history, "");
    assert_eq!(snapshot.pid, Some(FIRST_PID + 1));
    let first = f.fake.process(0);
    eventually("the kill", || !first.signals.lock().unwrap().is_empty()).await;
    f.manager.shutdown().await;
}

#[tokio::test]
async fn kills_a_shell_that_ignores_the_first_signals() {
    let f = fixture();
    f.fake
        .ignores
        .lock()
        .unwrap()
        .extend([PtySignal::Hangup, PtySignal::Terminate]);
    f.open().await;
    f.manager.shutdown().await;
    let signals = f.fake.process(0).signals.lock().unwrap().clone();
    let expected: &[PtySignal] = if cfg!(unix) {
        &[PtySignal::Hangup, PtySignal::Terminate, PtySignal::Kill]
    } else {
        &[PtySignal::Terminate, PtySignal::Kill]
    };
    assert_eq!(signals, expected);
}

#[tokio::test]
async fn closes_idle_and_stop_on_settle_terminals_and_reports_them() {
    let f = fixture_with(|o| {
        o.max_inactive_sessions = 1;
        o.host = Arc::new(ShellTable {
            command: Mutex::new(Ok(None)),
            checks: mpsc::unbounded_channel().0,
        });
    });
    let mut metadata = f.manager.subscribe_metadata();
    assert!(matches!(
        metadata.next().await,
        Some(MetadataEvent::Snapshot { terminals, .. }) if terminals.is_empty()
    ));
    f.open().await;
    assert!(matches!(
        metadata.next().await,
        Some(MetadataEvent::Upsert { terminal }) if terminal.status == Status::Running
    ));
    let mut settling = f.open_input("term-2");
    settling.stop_on_settle = Some(true);
    f.manager.open(settling).await.unwrap();
    assert!(!f.manager.has_active_subprocess("thread-1").await);
    f.manager.close_on_settle("thread-1").await;
    assert!(f.manager.list_metadata().is_empty());

    for terminal in ["term-3", "term-4"] {
        f.manager.open(f.open_input(terminal)).await.unwrap();
        let at = f.fake.count() - 1;
        f.fake.process(at).exit(0);
        eventually("the exit", || {
            f.manager
                .list_metadata()
                .iter()
                .all(|s| s.status == Status::Exited)
        })
        .await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Only the newest inactive session is retained.
    let listed = f.manager.list_metadata();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].terminal_id, "term-4");
    f.manager.shutdown().await;
}

struct ShellTable {
    command: Mutex<io::Result<Option<&'static str>>>,
    checks: mpsc::UnboundedSender<tokio::time::Instant>,
}

impl Host for ShellTable {
    fn process_table(&self) -> io::Result<Vec<vanish_terminal::process::ProcessEntry>> {
        use vanish_terminal::process::ProcessEntry;
        let command = *self
            .command
            .lock()
            .unwrap()
            .as_ref()
            .map_err(|e| io::Error::from(e.kind()))?;
        if command == Some("") {
            return Ok(Vec::new());
        }
        let mut table = vec![ProcessEntry {
            pid: FIRST_PID,
            ppid: 1,
            name: "bash".into(),
        }];
        if let Some(name) = command {
            table.push(ProcessEntry {
                pid: FIRST_PID + 100,
                ppid: FIRST_PID,
                name: name.into(),
            });
        }
        Ok(table)
    }

    fn terminal_processes(&self, _thread: &str, _terminal: &str, pids: Option<&[u32]>) {
        if pids.is_some() {
            let _ = self.checks.send(tokio::time::Instant::now());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn subprocess_checks_follow_the_terminal_and_wake_for_activity() {
    use tokio::time::Instant;
    let (checks, mut checked) = mpsc::unbounded_channel();
    let host = Arc::new(ShellTable {
        command: Mutex::new(Ok(None)),
        checks,
    });
    let f = fixture_with(|options| options.host = host.clone());
    f.open().await;
    let start = checked.recv().await.unwrap();
    let next = checked.recv().await.unwrap();
    assert_eq!(next - start, Duration::from_secs(1));
    let idle = checked.recv().await.unwrap();
    assert_eq!(idle - next, Duration::from_secs(30));
    *host.command.lock().unwrap() = Ok(Some("build"));
    f.manager.write(write("build"), None).await.unwrap();
    let active = checked.recv().await.unwrap();
    assert_eq!(active - idle, Duration::from_secs(1));
    assert_eq!(f.manager.list_metadata()[0].label, "build");
    let stable = checked.recv().await.unwrap();
    assert_eq!(stable - active, Duration::from_secs(1));
    let child = checked.recv().await.unwrap();
    assert_eq!(child - stable, Duration::from_secs(5));

    let mut viewer = f.attach("a", 100, 24).await;
    for _ in 0..3 {
        let now = Instant::now();
        f.fake.process(0).emit("progress").await;
        until(&mut viewer, output_contains("progress")).await;
        let refreshed = checked.recv().await.unwrap();
        assert_eq!(refreshed - now, Duration::from_secs(1));
    }
    *host.command.lock().unwrap() = Err(io::ErrorKind::PermissionDenied.into());
    f.manager.close_idle("thread-1", None, None).await;
    assert_eq!(f.manager.list_metadata().len(), 1);
    *host.command.lock().unwrap() = Ok(None);
    checked.recv().await.unwrap();
    assert!(!f.manager.list_metadata()[0].has_running_subprocess);
    *host.command.lock().unwrap() = Err(io::ErrorKind::PermissionDenied.into());
    assert!(f.manager.has_active_subprocess("thread-1").await);
    f.manager.close_idle("thread-1", None, None).await;
    assert_eq!(f.manager.list_metadata().len(), 1);
    *host.command.lock().unwrap() = Ok(Some(""));
    assert!(f.manager.has_active_subprocess("thread-1").await);
    f.manager.close_idle("thread-1", None, None).await;
    assert_eq!(f.manager.list_metadata().len(), 1, "the shell was missing");
    *host.command.lock().unwrap() = Ok(None);
    f.manager.close_idle("thread-1", None, None).await;
    assert!(f.manager.list_metadata().is_empty());
    tokio::time::advance(Duration::from_secs(65)).await;
    assert!(checked.is_empty());
    f.manager.shutdown().await;
}

/// Keeps every open waiting until the test lets it go on.
struct SlowLease {
    asked: tokio::sync::Semaphore,
    release: tokio::sync::Semaphore,
}

impl SlowLease {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            asked: tokio::sync::Semaphore::new(0),
            release: tokio::sync::Semaphore::new(0),
        })
    }
}

struct SlowHost(Arc<SlowLease>);

impl Host for SlowHost {
    fn workspace_lease<'a>(
        &'a self,
        _cwd: &'a std::path::Path,
    ) -> HostFuture<'a, Box<dyn std::any::Any + Send>> {
        Box::pin(async {
            self.0.asked.add_permits(1);
            self.0.release.acquire().await.unwrap().forget();
            Box::new(()) as Box<dyn std::any::Any + Send>
        })
    }
}

#[tokio::test]
async fn an_abandoned_open_finishes_or_is_closed_again() {
    for close_on_cancel in [false, true] {
        let lease = SlowLease::new();
        let f = fixture_with(|o| o.host = Arc::new(SlowHost(Arc::clone(&lease))));
        let manager = f.manager.clone();
        let input = f.open_input("term-1");
        let opening = tokio::spawn(async move {
            if close_on_cancel {
                manager.open_closing_on_cancel(input).await
            } else {
                manager.open(input).await
            }
        });
        lease.asked.acquire().await.unwrap().forget();
        opening.abort();
        assert!(opening.await.unwrap_err().is_cancelled());
        lease.release.add_permits(1);
        eventually("the shell", || f.fake.count() == 1).await;
        if close_on_cancel {
            let process = f.fake.process(0);
            eventually("the close", || {
                f.manager.list_metadata().is_empty() && !process.signals.lock().unwrap().is_empty()
            })
            .await;
        } else {
            eventually("the session", || {
                f.manager.list_metadata().first().map(|s| s.status) == Some(Status::Running)
            })
            .await;
        }
        f.manager.shutdown().await;
    }
}
