//! The terminal service on the system's real PTY. Every process started here is a descendant of
//! a shell this test opened, and is checked by the id that shell reported.

use std::time::Duration;

use vanish_terminal::process::process_table;
use vanish_terminal::types::*;
use vanish_terminal::{Options, OutputStream, TerminalManager};

const SHELL: &str = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };

struct Terminal {
    manager: TerminalManager,
    stream: OutputStream,
    pid: u32,
    /// Output not yet matched.
    output: String,
    events: Vec<Event>,
    _directory: tempfile::TempDir,
}

fn input(data: &str) -> WriteInput {
    WriteInput {
        thread_id: "thread-1".into(),
        terminal_id: "term-1".into(),
        data: data.into(),
        ..WriteInput::default()
    }
}

impl Terminal {
    async fn open() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let mut options = Options::new(directory.path().join("logs"));
        options.poll_interval = Duration::from_millis(200);
        let manager = TerminalManager::start(options).unwrap();
        let attach = AttachInput {
            observe: ObserveInput {
                thread_id: "thread-1".into(),
                terminal_id: "term-1".into(),
                ..ObserveInput::default()
            },
            cwd: Some(directory.path().to_string_lossy().into_owned()),
            cols: Some(100),
            rows: Some(30),
            env: Some(
                [
                    ("T3CODE_TERMINAL_SHELL".to_owned(), SHELL.to_owned()),
                    ("PS1".to_owned(), "$ ".to_owned()),
                ]
                .into(),
            ),
            ..AttachInput::default()
        };
        let mut stream = manager.attach(attach, "test").await.unwrap();
        let first = stream.next().await.unwrap();
        let AttachEvent::Snapshot { snapshot, .. } = &first[0] else {
            panic!("no snapshot: {first:?}");
        };
        assert_eq!(snapshot.status, Status::Running, "{:?}", snapshot.error);
        let pid = snapshot.pid.unwrap();
        Self {
            manager,
            stream,
            pid,
            output: String::new(),
            events: Vec::new(),
            _directory: directory,
        }
    }

    async fn send(&mut self, data: &str) {
        self.manager.write(input(data), Some("test")).await.unwrap();
    }

    async fn read(&mut self) {
        for event in self.stream.next().await.unwrap() {
            let AttachEvent::Event(event) = event else {
                continue;
            };
            match &event.body {
                EventBody::Output { data } => {
                    self.output.push_str(data);
                    // What a real terminal would answer: ConPTY and shells ask where the
                    // cursor is.
                    if data.contains("\x1b[6n") {
                        let reply = WriteInput {
                            reply: true,
                            ..input("\x1b[1;1R")
                        };
                        self.manager.write(reply, Some("test")).await.unwrap();
                    }
                }
                _ => self.events.push(event),
            }
        }
    }

    /// Waits for `needle` in the output and returns what preceded it.
    async fn expect(&mut self, needle: &str) -> String {
        let found = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Some(at) = self.output.find(needle) {
                    let before = self.output[..at].to_owned();
                    self.output.drain(..at + needle.len());
                    return before;
                }
                self.read().await;
            }
        })
        .await;
        found.unwrap_or_else(|_| panic!("no {needle:?} in {:?}", self.output))
    }

    async fn event(&mut self, wanted: impl Fn(&EventBody) -> bool) -> EventBody {
        let found = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Some(at) = self.events.iter().position(|e| wanted(&e.body)) {
                    return self.events.drain(..=at).next_back().unwrap().body;
                }
                self.read().await;
            }
        })
        .await;
        found.unwrap_or_else(|_| panic!("no such event in {:?}", self.events))
    }

    /// The id printed as `PID:<n>:`.
    async fn reported_pid(&mut self) -> u32 {
        loop {
            self.expect("PID:").await;
            let digits = self.expect(":").await;
            if let Ok(pid) = digits.parse() {
                return pid;
            }
        }
    }

    async fn close(&self) {
        self.manager
            .close(CloseInput {
                thread_id: "thread-1".into(),
                terminal_id: Some("term-1".into()),
                ..CloseInput::default()
            })
            .await;
    }
}

fn alive(pid: u32) -> bool {
    process_table().unwrap().iter().any(|p| p.pid == pid)
}

async fn gone(pid: u32) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while alive(pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("process {pid} is still running"));
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_commands_resizes_and_reports_the_exit_code() {
    let mut terminal = Terminal::open().await;
    let echo = if cfg!(windows) {
        "echo he^llo-wide-中文\r"
    } else {
        "echo he''llo-wide-中文\r"
    };
    terminal.send(echo).await;
    terminal.expect("hello-wide-中文").await;

    let resize = ResizeInput {
        thread_id: "thread-1".into(),
        terminal_id: "term-1".into(),
        cols: 93,
        rows: 21,
    };
    terminal.manager.resize(resize, Some("test")).await.unwrap();
    if cfg!(windows) {
        terminal.send("mode con\r").await;
        terminal.expect("Columns:").await;
        let columns = terminal.expect("\n").await;
        assert!(columns.contains("93"), "{columns:?}");
    } else {
        terminal.send("stty size\r").await;
        terminal.expect("21 93").await;
    }

    terminal.send("exit 7\r").await;
    let exited = terminal
        .event(|b| matches!(b, EventBody::Exited { .. }))
        .await;
    assert_eq!(
        exited,
        EventBody::Exited {
            exit_code: Some(7),
            exit_signal: (!cfg!(windows)).then_some(0),
        }
    );
    gone(terminal.pid).await;
    terminal.manager.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_interrupts_and_a_running_command_is_noticed() {
    let mut terminal = Terminal::open().await;
    let (long, name) = if cfg!(windows) {
        ("ping -n 90 127.0.0.1\r", "PING")
    } else {
        ("sleep 90\r", "sleep")
    };
    terminal.send(long).await;
    let running = terminal
        .event(|b| {
            matches!(
                b,
                EventBody::Activity {
                    has_running_subprocess: true,
                    ..
                }
            )
        })
        .await;
    let EventBody::Activity { label, .. } = running else {
        unreachable!();
    };
    assert_eq!(label, name);
    assert!(terminal.manager.has_active_subprocess("thread-1").await);
    terminal.manager.close_idle("thread-1", None, None).await;
    assert_eq!(terminal.manager.list_metadata().len(), 1);

    terminal.send("\x03").await;
    terminal
        .event(|b| {
            matches!(
                b,
                EventBody::Activity {
                    has_running_subprocess: false,
                    ..
                }
            )
        })
        .await;
    let echo = if cfg!(windows) {
        "echo af^ter\r"
    } else {
        "echo af''ter\r"
    };
    terminal.send(echo).await;
    terminal.expect("after").await;
    terminal.manager.close_idle("thread-1", None, None).await;
    assert!(terminal.manager.list_metadata().is_empty());
    gone(terminal.pid).await;
    terminal.manager.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_ends_what_the_shell_started() {
    let mut terminal = Terminal::open().await;
    // On Windows, a process with its own hidden console, which closing the pseudo console
    // alone would leave running. On Linux, the foreground job.
    let start = if cfg!(windows) {
        "powershell -NoProfile -Command \"'P'+'ID:'+(Start-Process ping.exe -ArgumentList '-n','120','127.0.0.1' -WindowStyle Hidden -PassThru).Id+':'\"\r"
    } else {
        "sh -c 'echo P\"\"ID:$$:; exec sleep 120'\r"
    };
    terminal.send(start).await;
    let child = terminal.reported_pid().await;
    assert!(alive(child), "{child} should be running");
    terminal.close().await;
    gone(child).await;
    gone(terminal.pid).await;
    terminal.manager.shutdown().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_signalled_shell_reports_its_signal() {
    let mut terminal = Terminal::open().await;
    terminal.send("kill -KILL $$\r").await;
    let exited = terminal
        .event(|b| matches!(b, EventBody::Exited { .. }))
        .await;
    assert_eq!(
        exited,
        EventBody::Exited {
            exit_code: Some(0),
            exit_signal: Some(9),
        }
    );
    terminal.manager.shutdown().await;
}
