//! The terminal service on the system's real PTY. Every process started here is a descendant of
//! a shell this test opened, and is checked by the id that shell reported.
// Clippy allows these in tests, but not in their helper functions.
#![allow(clippy::unwrap_used, clippy::panic)]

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
        Self::open_with(tempfile::tempdir().unwrap(), Vec::new()).await
    }

    async fn open_with(directory: tempfile::TempDir, env: Vec<(String, String)>) -> Self {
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
                .into_iter()
                .chain(env)
                .collect(),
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
    // A terminal that printed during the check is left open, so ask until the prompt has settled.
    tokio::time::timeout(Duration::from_secs(10), async {
        while !terminal.manager.list_metadata().is_empty() {
            terminal.manager.close_idle("thread-1", None, None).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    gone(terminal.pid).await;
    terminal.manager.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_ends_what_the_shell_started() {
    let mut terminal = Terminal::open().await;
    // On Windows, a program on the terminal's console whose parent has already ended. On Linux,
    // the foreground job.
    let start = if cfg!(windows) {
        "powershell -NoProfile -Command \"'P'+'ID:'+(Start-Process ping.exe -ArgumentList '-n','120','127.0.0.1' -NoNewWindow -RedirectStandardOutput ping.log -PassThru).Id+':'\"\r"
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

/// What closing a terminal ends on Windows, with copies of this test program as the programs.
#[cfg(windows)]
mod windows_close {
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use super::*;

    const DETACHED_PROCESS: u32 = 0x8;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;

    fn program(exe: &Path, role: &str, directory: &Path) -> Command {
        let mut command = Command::new(exe);
        command
            .args(["--ignored", "--exact", "windows_close::stand_in"])
            .env("VANISH_ROLE", role)
            .env("VANISH_DIR", directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    /// This test program marked as a GUI program, which gets no console.
    fn gui_copy(directory: &Path) -> PathBuf {
        let mut image = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let header = u32::from_le_bytes(image[0x3c..0x40].try_into().unwrap()) as usize;
        // IMAGE_OPTIONAL_HEADER.Subsystem, after the signature and the file header.
        let subsystem = header + 24 + 68;
        assert_eq!(image[subsystem..subsystem + 2], [3, 0]);
        image[subsystem] = 2;
        let path = directory.join("gui.exe");
        std::fs::write(&path, image).unwrap();
        path
    }

    fn report(directory: &Path, name: &str) {
        let partial = directory.join(format!("{name}.partial"));
        std::fs::write(&partial, std::process::id().to_string()).unwrap();
        std::fs::rename(partial, directory.join(format!("{name}.pid"))).unwrap();
    }

    async fn pid_of(directory: &Path, name: &str) -> u32 {
        let path = directory.join(format!("{name}.pid"));
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Ok(pid) = std::fs::read_to_string(&path) {
                    return pid.parse().unwrap();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{name} did not start"))
    }

    /// Stays until the test writes `stop`, and never longer than two minutes.
    async fn stay(directory: &Path) {
        for _ in 0..2400 {
            if directory.join("stop").exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn launch_command() -> String {
        let exe = std::env::current_exe().unwrap();
        format!(
            "\"{}\" --ignored --exact windows_close::stand_in\r",
            exe.display()
        )
    }

    fn launch_env(directory: &Path) -> Vec<(String, String)> {
        vec![
            ("VANISH_ROLE".into(), "launch".into()),
            (
                "VANISH_DIR".into(),
                directory.to_string_lossy().into_owned(),
            ),
        ]
    }

    /// Not a test: the programs the tests below start.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "started by the tests below"]
    // What it starts is meant to outlive it; each ends by itself.
    #[allow(clippy::zombie_processes)]
    async fn stand_in() {
        let (Ok(role), Some(directory)) =
            (std::env::var("VANISH_ROLE"), std::env::var_os("VANISH_DIR"))
        else {
            return;
        };
        let directory = PathBuf::from(directory);
        let exe = std::env::current_exe().unwrap();
        match role.as_str() {
            // In a terminal: starts one program of each kind and stays in the foreground.
            "launch" => {
                // A new process group does not get Ctrl+C.
                program(&exe, "stubborn", &directory)
                    .creation_flags(CREATE_NEW_PROCESS_GROUP)
                    .spawn()
                    .unwrap();
                program(&exe, "detached", &directory)
                    .creation_flags(DETACHED_PROCESS)
                    .spawn()
                    .unwrap();
                program(&gui_copy(&directory), "gui", &directory)
                    .spawn()
                    .unwrap();
            }
            "stubborn" => {
                program(&exe, "grandchild", &directory).spawn().unwrap();
            }
            // A terminal service of its own, for the test to kill.
            "server" => {
                let workspace = tempfile::tempdir_in(&directory).unwrap();
                let mut terminal = Terminal::open_with(workspace, launch_env(&directory)).await;
                std::fs::write(directory.join("shell"), terminal.pid.to_string()).unwrap();
                terminal.send(&launch_command()).await;
                loop {
                    terminal.read().await;
                }
            }
            _ => {}
        }
        report(&directory, &role);
        stay(&directory).await;
    }

    /// The programs on the terminal's console end; the others stay until told to stop.
    async fn assert_only_the_console_programs_ended(
        directory: &Path,
        shell: u32,
        on_console: &[u32],
    ) {
        for &pid in on_console.iter().chain([&shell]) {
            gone(pid).await;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        let detached = pid_of(directory, "detached").await;
        let gui = pid_of(directory, "gui").await;
        assert!(alive(detached), "the detached program was ended");
        assert!(alive(gui), "the GUI program was ended");
        std::fs::write(directory.join("stop"), "").unwrap();
        gone(detached).await;
        gone(gui).await;
    }

    async fn started(directory: &Path) -> [u32; 3] {
        for name in ["detached", "gui"] {
            pid_of(directory, name).await;
        }
        [
            pid_of(directory, "launch").await,
            pid_of(directory, "stubborn").await,
            pid_of(directory, "grandchild").await,
        ]
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn closing_keeps_gui_and_detached_programs() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir_in(directory.path()).unwrap();
        let mut terminal = Terminal::open_with(workspace, launch_env(directory.path())).await;
        terminal.send(&launch_command()).await;
        let [launch, stubborn, grandchild] = started(directory.path()).await;

        terminal.send("\x03").await;
        gone(launch).await;
        assert!(alive(stubborn) && alive(grandchild), "Ctrl+C ended them");

        terminal.close().await;
        let on_console = [stubborn, grandchild];
        assert_only_the_console_programs_ended(directory.path(), terminal.pid, &on_console).await;
        terminal.manager.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_crashed_server_leaves_the_same_programs() {
        let directory = tempfile::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let mut server = program(&exe, "server", directory.path()).spawn().unwrap();
        let on_console = started(directory.path()).await;
        let shell = std::fs::read_to_string(directory.path().join("shell")).unwrap();

        server.kill().unwrap();
        server.wait().unwrap();
        let shell = shell.parse().unwrap();
        assert_only_the_console_programs_ended(directory.path(), shell, &on_console).await;
    }
}
