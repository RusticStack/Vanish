//! Runs scripts through the real shells of this PC. PowerShell is started without its profile and
//! without saving history, Bash with a home of its own, so nothing of the user is touched.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use vanish_contracts::{OrchestrationV2LinkOrigin, ProjectScript, ProjectScriptIcon};
use vanish_setup::{MayWrite, Observe, Outcome, Run, SetupError, SetupScripts, Started, Trigger};
use vanish_terminal::pty::{NativePty, PtySpawn, PtySpawner, Spawned};
use vanish_terminal::{Options, TerminalManager};

const BASH: &str = "C:\\Program Files\\Git\\bin\\bash.exe";
/// While builds use every core, Git Bash needs up to 0.2 s for each typed character.
const PATIENCE: Duration = Duration::from_secs(600);

/// Starts PowerShell with this command after its usual one.
struct Clean(&'static str);

const NO_HISTORY: &str = "; Set-PSReadLineOption -HistorySaveStyle SaveNothing";
/// As with a screen reader, or where the module is missing.
const NO_LINE_EDITOR: &str = "; Remove-Module PSReadLine";

impl PtySpawner for Clean {
    fn spawn(&self, mut request: PtySpawn) -> std::io::Result<Spawned> {
        if let Some(command) = request.args.iter().position(|arg| arg == "-Command") {
            request.args[command + 1].push_str(self.0);
            request.args.insert(command, "-NoProfile".to_owned());
        }
        NativePty.spawn(request)
    }
}

struct World {
    scripts: SetupScripts,
    terminals: TerminalManager,
    lines: Arc<Mutex<Vec<String>>>,
    folder: tempfile::TempDir,
    may_write: Option<MayWrite>,
    origin: Option<OrchestrationV2LinkOrigin>,
}

impl World {
    fn new(shell: &str) -> Self {
        Self::with(shell, NO_HISTORY)
    }

    fn with(shell: &str, startup: &'static str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mut options = Options::new(folder.path().join("logs"));
        options.shell = Some(shell.to_owned());
        options.spawner = Arc::new(Clean(startup));
        let home = folder.path().to_string_lossy().into_owned();
        options.env.insert("HOME".to_owned(), home);
        options.env.remove("HISTFILE");
        let terminals = TerminalManager::start(options).unwrap();
        Self {
            scripts: SetupScripts::new(terminals.clone(), CancellationToken::new()),
            terminals,
            lines: Arc::default(),
            folder,
            may_write: None,
            origin: None,
        }
    }

    async fn start(&self, command: &str, trigger: Trigger) -> Result<Outcome, SetupError> {
        let script = ProjectScript {
            id: "setup".to_owned(),
            name: "Setup".to_owned(),
            command: command.to_owned(),
            icon: ProjectScriptIcon::Play,
            run_on_worktree_create: true,
            run_on_settle: Some(true),
            stop_on_settle: None,
            r#async: None,
            preview_url: None,
            auto_open_preview: None,
        };
        let lines = Arc::clone(&self.lines);
        let cwd = self.folder.path().to_string_lossy().into_owned();
        self.scripts
            .run_for_thread(Run {
                thread_id: "thread-1",
                link_origin: self.origin.as_ref(),
                project_root: &cwd,
                scripts: &[script],
                worktree: &cwd,
                trigger,
                may_write: self.may_write.clone(),
                observe: Some(Observe {
                    on_line: Some(Arc::new(move |line| {
                        lines.lock().unwrap().push(line.to_owned());
                    })),
                }),
            })
            .await
    }

    async fn started(&self, command: &str) -> Started {
        match self.start(command, Trigger::Setup).await.unwrap() {
            Outcome::Started(started) => *started,
            _ => panic!("not started"),
        }
    }

    /// The exit code and what the script printed.
    async fn run(&self, command: &str) -> (Option<i64>, Vec<String>) {
        self.lines.lock().unwrap().clear();
        let completion = self.started(command).await.completion.unwrap();
        let stop = CancellationToken::new();
        let finished = tokio::time::timeout(PATIENCE, completion.wait(&stop))
            .await
            .unwrap_or_else(|_| panic!("no end of {command:?}: {:?}", self.lines.lock().unwrap()))
            .unwrap();
        let lines = std::mem::take(&mut *self.lines.lock().unwrap());
        (finished.exit_code, lines)
    }

    async fn check(&self, cases: &[(&str, i64, &[&str])]) {
        for (command, code, expected) in cases {
            let (exit_code, lines) = self.run(command).await;
            println!("{command:?}: {lines:?}");
            assert_eq!(exit_code, Some(*code), "{command:?}: {lines:?}");
            for line in *expected {
                assert!(lines.iter().any(|l| l == line), "{command:?}: {lines:?}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn powershell_reports_how_a_script_ended() {
    // Longer than one variable can be.
    let long = format!("('{}').Length", "x".repeat(40_000));
    for startup in [NO_HISTORY, NO_LINE_EDITOR] {
        let world = World::with("pwsh.exe", startup);
        world
            .check(&[
                (
                    "Write-Output \"it's ready\"\r\nWrite-Output 'it\u{2019}\u{2019}s $literal'",
                    0,
                    &["it's ready", "it\u{2019}s $literal"],
                ),
                (
                    "Write-Output $env:VANISH_WORKTREE_PATH.Length.GetType().Name",
                    0,
                    &["Int32"],
                ),
                ("if (", 1, &[]),
                ("Write-Output started\nthrow 'boom'", 1, &["started"]),
                ("cmd /c exit 7", 7, &[]),
                ("cmd /c exit 0\nGet-Item ./missing", 1, &[]),
                ("cmd /c exit 3\nWrite-Output ok", 3, &["ok"]),
                ("end {\n  Get-Item ./missing\n}", 1, &[]),
                (
                    "Write-Output \"[$(Get-ChildItem Env:VANISH_SETUP_SCRIPT_*)]\"",
                    0,
                    &["[]"],
                ),
                (&long, 0, &["40000"]),
            ])
            .await;
        // Each success closed its terminal, and the next run replaced the one before it.
        assert!(world.terminals.list_metadata().len() <= 1);
        world.terminals.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn git_bash_reports_how_a_script_ended() {
    if !Path::new(BASH).exists() {
        return;
    }
    let world = World::new(BASH);
    // Just long enough to be typed in several lines.
    let long = format!("x='{}'\necho \"${{#x}}\"", "a\\b".repeat(130));
    world
        .check(&[
            (
                "if true; then\r\n  echo \"it's\" '$literal' \"a\\\\b\"\r\nfi",
                0,
                &["it's $literal a\\b"],
            ),
            ("[ -n \"$VANISH_WORKTREE_PATH\" ] && echo set", 0, &["set"]),
            ("echo before; exit 7", 7, &["before"]),
            ("if (", 2, &[]),
            (&long, 0, &["390"]),
        ])
        .await;
    world.terminals.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_the_wait_closes_the_terminal() {
    let world = World::new("pwsh.exe");
    let started = world.started("Start-Sleep 600").await;
    assert!(started.command_written.wait().await);
    let stop = CancellationToken::new();
    stop.cancel();
    assert_eq!(started.completion.unwrap().wait(&stop).await, None);
    let running = world.terminals.list_metadata();
    assert!(running.iter().all(|t| t.pid.is_none()), "{running:?}");
    world.terminals.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cmd_is_refused_when_the_end_is_wanted() {
    let world = World::new("cmd.exe");
    let refused = world.start("echo hi", Trigger::Settle).await;
    assert!(matches!(refused, Err(SetupError::UnsupportedShell { .. })));
    world.terminals.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_runs_without_permission() {
    let mut world = World::new("pwsh.exe");
    world.may_write = Some(Arc::new(|| Box::pin(std::future::ready(false))));
    let marker = world.folder.path().join("ran");
    let started = world.started("New-Item ran").await;
    assert!(!started.command_written.wait().await);
    let stop = CancellationToken::new();
    let finished = started.completion.unwrap().wait(&stop).await.unwrap();
    assert!(finished.skipped && finished.exit_code.is_none());

    world.may_write = None;
    world.origin = Some(OrchestrationV2LinkOrigin {
        session_id: "link".to_owned(),
        label: "Link".to_owned(),
        access: None,
        adopted: None,
    });
    let fenced = world.start("New-Item ran", Trigger::Settle).await.unwrap();
    assert!(matches!(fenced, Outcome::SkippedForLink));
    assert_eq!(world.terminals.list_metadata().len(), 1);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!marker.exists());
    world.terminals.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_wait_closes_the_terminal() {
    let world = World::new("pwsh.exe");
    let started = world.started("Start-Sleep 600").await;
    assert!(started.command_written.wait().await);
    let (stop, completion) = (CancellationToken::new(), started.completion.unwrap());
    let wait = completion.wait(&stop);
    assert!(
        tokio::time::timeout(Duration::from_millis(500), wait)
            .await
            .is_err()
    );
    let closed = async {
        while world
            .terminals
            .list_metadata()
            .iter()
            .any(|t| t.pid.is_some())
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), closed)
        .await
        .unwrap();
    world.terminals.shutdown().await;
}
