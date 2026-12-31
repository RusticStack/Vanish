//! Workflow runs from start to end, over a real database and real commands.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use support::{FakeClock, StandIn};
use tokio::sync::Notify;
use vanish_contracts as wire;
use vanish_db::Database;
use vanish_github::model::{Check, CheckStatus, State};
use vanish_github::pull::{Detail, PullRef, PullRequest};
use vanish_workflows::host::{AgentEnd, RunEventKind};
use vanish_workflows::time::SystemClock;
use vanish_workflows::workflow::{Address, Config, Signal, Start, Workflows};
use vanish_workflows::{HookHttpRequest, handle_hook, run_timer, tasks::ScheduledTasks};
use wire::WorkflowRunStatus as Status;

struct Home {
    dir: tempfile::TempDir,
    clock: FakeClock,
    host: Arc<StandIn>,
}

impl Home {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("workflows");
        std::fs::create_dir(&folder).unwrap();
        for (name, source) in files {
            std::fs::write(folder.join(name), source).unwrap();
        }
        let host = StandIn::new(dir.path().to_owned());
        Self {
            dir,
            clock: FakeClock::at("2026-07-01T10:00:00Z"),
            host,
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join("workflows").join(name)
    }

    async fn open(&self) -> (Database, Workflows) {
        let db = Database::open(self.dir.path().join("state.sqlite")).unwrap();
        let workflows = Workflows::open(
            db.clone(),
            self.host.clone(),
            Arc::new(self.clock.clone()),
            Arc::new(Notify::new()),
            Config {
                directory: self.dir.path().join("workflows"),
            },
        )
        .await
        .unwrap();
        (db, workflows)
    }

    /// Lines the commands of a workflow appended to `log`.
    fn log(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.file("log")).unwrap_or_default();
        text.lines().map(|l| l.trim().to_owned()).collect()
    }
}

fn save_input(source: &str, before: Option<&str>) -> wire::WorkflowDefinitionSaveInput {
    wire::WorkflowDefinitionSaveInput {
        name: "demo.yaml".to_owned(),
        source: source.to_owned(),
        if_source: before.map(str::to_owned),
    }
}

#[tokio::test]
async fn saving_a_definition_requires_the_file_that_was_reviewed() {
    let original = "steps:\n  - stop: original\n";
    let theirs = "steps:\n  - stop: outside edit\n";
    let mine = "steps:\n  - stop: in app\n";
    let home = Home::new(&[("demo.yaml", original)]);
    let (_, workflows) = home.open().await;
    let path = home.file("demo.yaml");
    let first = workflows.definitions().files.remove(0);
    std::fs::write(&path, theirs).unwrap();
    let refused = workflows
        .save_definition(save_input(mine, Some(&first.source)))
        .await
        .unwrap();
    assert!(!refused.changed && !refused.problems.is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    assert_eq!(workflows.definitions().files[0].source, theirs);
    assert!(
        !workflows
            .save_definition(save_input(mine, None))
            .await
            .unwrap()
            .changed
    );
    // Review the change, then retry after a lost reply.
    for _ in 0..2 {
        assert!(
            workflows
                .save_definition(save_input(mine, Some(theirs)))
                .await
                .unwrap()
                .changed
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
    }
    std::fs::remove_file(&path).unwrap();
    assert!(
        !workflows
            .save_definition(save_input(original, Some(mine)))
            .await
            .unwrap()
            .changed
    );
    assert!(!path.exists());
    assert!(
        workflows
            .save_definition(save_input(original, None))
            .await
            .unwrap()
            .changed
    );
}

#[tokio::test]
async fn creating_a_workflow_is_different_from_editing_an_empty_file() {
    let home = Home::new(&[("demo.yaml", "")]);
    let (_, workflows) = home.open().await;
    let path = home.file("demo.yaml");
    let source = "steps:\n  - stop: mine\n";
    let create = workflows
        .save_definition(save_input(source, None))
        .await
        .unwrap();
    assert!(!create.changed);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
    let edit = workflows
        .save_definition(save_input(source, Some("")))
        .await
        .unwrap();
    assert!(edit.changed);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);

    // Saving a definition the folder cannot read back would hide its contents.
    let big = format!("{source}# {}\n", "a".repeat(512 * 1024));
    let refused = workflows
        .save_definition(save_input(&big, Some(source)))
        .await
        .unwrap();
    assert!(!refused.changed && !refused.problems.is_empty());
    assert_eq!(std::fs::read_to_string(path).unwrap(), source);
}

#[tokio::test]
async fn two_editors_cannot_both_replace_the_same_definition() {
    let original = "steps:\n  - stop: original\n";
    let home = Home::new(&[("demo.yaml", original)]);
    let (_, workflows) = home.open().await;
    let save = |source| workflows.save_definition(save_input(source, Some(original)));
    let a = "steps:\n  - stop: first\n";
    let b = "steps:\n  - stop: second\n";
    let (one, two) = tokio::join!(save(a), save(b));
    let first = one.unwrap().changed;
    assert_ne!(first, two.unwrap().changed);
    let disk = std::fs::read_to_string(home.file("demo.yaml")).unwrap();
    assert_eq!(disk, if first { a } else { b });
    assert_eq!(workflows.definitions().files[0].source, disk);
}

/// A command that appends a word to `log`, in the shell of this system.
fn note(word: &str) -> String {
    format!("'echo {word}>> log'")
}

async fn start(workflows: &Workflows, name: &str, input: Value) -> String {
    workflows
        .start(name, input, Start::default())
        .await
        .unwrap()
}

async fn until(
    workflows: &Workflows,
    run: &str,
    what: &str,
    ready: impl Fn(&wire::WorkflowRunDetail) -> bool,
) -> wire::WorkflowRunDetail {
    let mut changes = workflows.subscribe_changes();
    let started = Instant::now();
    loop {
        let detail = workflows.get(run).await.unwrap();
        if ready(&detail) {
            return detail;
        }
        let left = Duration::from_secs(20).saturating_sub(started.elapsed());
        assert!(
            tokio::time::timeout(left, changes.changed()).await.is_ok(),
            "waited for {what}; the run is {:?} {:?}, steps {:#?}",
            detail.run.status,
            detail.run.detail,
            detail.steps
        );
    }
}

async fn ended(workflows: &Workflows, run: &str, status: Status) -> wire::WorkflowRunDetail {
    until(workflows, run, &format!("{status:?}"), |d| {
        d.run.status == status && d.run.ended_at.is_some()
    })
    .await
}

fn open_step(detail: &wire::WorkflowRunDetail, name: &str) -> bool {
    detail
        .steps
        .iter()
        .any(|s| s.name == name && s.ended_at.is_none())
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn a_run_survives_restarts_and_a_finished_step_never_runs_twice() {
    let yaml = format!(
        "steps:\n  - {{ id: a, run: {} }}\n  - {{ id: go, wait: {{}}, returns: {{ type: string }} }}\n  \
         - {{ id: b, run: {} }}\nresult: ${{{{ steps.go.output }}}}\n",
        note("a"),
        note("b")
    );
    let home = Home::new(&[("keep.yaml", &yaml)]);
    let first = runtime();
    let run = first.block_on(async {
        let (_db, workflows) = home.open().await;
        let run = start(&workflows, "keep", json!({})).await;
        until(&workflows, &run, "the wait", |d| open_step(d, "go")).await;
        run
    });
    drop(first);
    // The file changes under it, at the same version: finished steps stay as they were.
    std::fs::write(home.file("keep.yaml"), yaml.replace("echo a", "echo again")).unwrap();
    runtime().block_on(async {
        let (_db, workflows) = home.open().await;
        workflows.run_due().await;
        let address = || Address::Run {
            run_id: run.clone(),
            wait: "go".to_owned(),
        };
        let wrong = workflows
            .signal(address(), json!(3), Signal::default())
            .await;
        assert!(
            wrong
                .unwrap_err()
                .to_string()
                .contains("does not fit what go waits for")
        );
        let signal = Signal {
            id: Some("once".to_owned()),
            ..Signal::default()
        };
        let first = workflows
            .signal(address(), json!("ok"), signal.clone())
            .await;
        let again = workflows.signal(address(), json!("ok"), signal).await;
        assert_eq!(format!("{:?}", first.unwrap()), "Delivered");
        assert_eq!(format!("{:?}", again.unwrap()), "AlreadyDelivered");
        ended(&workflows, &run, Status::Completed).await;
    });
    assert_eq!(home.log(), ["a", "b"]);
}

mod writers {
    use std::fs::File;
    use std::io::{ErrorKind, Read, Write};
    use std::net::TcpStream;
    use std::path::Path;
    use std::process::{Command, Stdio};

    use tokio::net::TcpListener;
    use vanish_terminal::process::{ProcessTree, RunInput, TreeChild, run};

    use super::*;

    const ARGS: [&str; 3] = ["--ignored", "--exact", "writers::stand_in"];

    fn lock(name: impl AsRef<Path>) -> File {
        let name = name.as_ref();
        let file = File::options()
            .create(true)
            .read(true)
            .append(true)
            .open(name)
            .unwrap();
        file.try_lock()
            .unwrap_or_else(|error| panic!("could not lock {}: {error}", name.display()));
        file
    }

    // The creation barrier precedes any write. Otherwise both processes connect holding their lock.
    #[test]
    #[ignore = "the workflow and its command start this program"]
    #[allow(
        clippy::zombie_processes,
        reason = "the detached child must outlive the command"
    )]
    fn stand_in() {
        let Ok(address) = std::env::var("VANISH_TEST_WRITERS") else {
            return;
        };
        let child = std::env::var_os("VANISH_TEST_CHILD").is_some();
        if Path::new("creating").exists() {
            let mut connection = TcpStream::connect(address).unwrap();
            let _ = connection.read(&mut [0]);
            return;
        }
        let file = lock(if child { "child" } else { "parent" });
        if !child {
            let mut log = File::options()
                .create(true)
                .append(true)
                .open("log")
                .unwrap();
            writeln!(log, "began").unwrap();
            if Path::new("go").exists() {
                let _child = lock("child");
                writeln!(log, "ran").unwrap();
                return;
            }
        }
        let mut connection = TcpStream::connect(address).unwrap();
        if child {
            let mut byte = [0];
            if connection.read_exact(&mut byte).is_ok() {
                connection.write_all(&byte).unwrap();
            }
            drop(file);
            return;
        }
        // The invented program starts a child in its own job or process group.
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(ARGS)
            .env("VANISH_TEST_CHILD", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            // Redirecting stdio alone still inherits the original pipes. The command could
            // never read EOF while the deliberately detached writer waits for our reply.
            command.creation_flags(0x0800_0000).inherit_handles(false);
        }
        let mut writer = command.spawn().unwrap();
        if !Path::new("detach").exists() {
            writer.wait().unwrap();
        }
        drop(file);
    }

    async fn prepare(cleanup: bool) -> (Home, RunInput, TcpListener) {
        let exe = std::env::current_exe().unwrap().display().to_string();
        let argv = std::iter::once(exe.as_str())
            .chain(ARGS)
            .collect::<Vec<_>>();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let command = format!(
            "run: {}\n    env: {{ VANISH_TEST_WRITERS: '{address}' }}\n",
            json!(argv)
        );
        let yaml = if cleanup {
            format!("steps:\n  - {{ id: hold, wait: {{}} }}\non_end:\n    {command}")
        } else {
            format!("concurrency: 1\nsteps:\n  - id: a\n    allow_failure: true\n    {command}")
        };
        let home = Home::new(&[("cut.yaml", &yaml)]);
        let input = RunInput {
            command: exe,
            args: ARGS.map(str::to_owned).into(),
            cwd: Some(home.file("")),
            env: vec![("VANISH_TEST_WRITERS".to_owned(), Some(address))],
            ..RunInput::default()
        };
        (home, input, listener)
    }

    async fn connected(listener: &TcpListener) -> TcpStream {
        let (socket, _) = tokio::time::timeout(Duration::from_secs(15), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let socket = socket.into_std().unwrap();
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
    }

    async fn ready(listener: &TcpListener) -> [TcpStream; 2] {
        [connected(listener).await, connected(listener).await]
    }

    fn exited(connections: impl IntoIterator<Item = TcpStream>) {
        for mut connection in connections {
            match connection.read(&mut [0]) {
                Ok(0) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                    ) => {}
                other => panic!("a writer did not exit: {other:?}"),
            }
        }
    }

    #[test]
    #[ignore = "the crash test starts this server in a separate process"]
    fn disposable_server() {
        let Some(dir) = std::env::var_os("VANISH_TEST_SERVER_DIR").map(PathBuf::from) else {
            return;
        };
        runtime().block_on(async {
            let workflows = Workflows::open(
                Database::open(dir.join("state.sqlite")).unwrap(),
                StandIn::new(dir.clone()),
                Arc::new(SystemClock),
                Arc::new(Notify::new()),
                Config {
                    directory: dir.join("workflows"),
                },
            )
            .await
            .unwrap();
            start(&workflows, "cut", json!({})).await;
            std::future::pending::<()>().await;
        });
    }

    fn launch_server(home: &Home) -> TreeChild {
        ProcessTree::spawn(
            tokio::process::Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "writers::disposable_server"])
                .env("VANISH_TEST_SERVER_DIR", home.dir.path())
                .kill_on_drop(true),
        )
        .unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn killing_the_server_at_process_creation_also_requires_resume() {
        let (home, _, listener) = prepare(false).await;
        std::fs::write(home.file("creating"), "").unwrap();
        let mut server = launch_server(&home);
        let first = connected(&listener).await;
        server.child.kill().await.unwrap();
        let (_db, workflows) = home.open().await;
        assert_eq!(workflows.run_due().await, None);
        let runs = workflows.list(Default::default()).await.unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].status, Status::Paused);
        assert!(home.log().is_empty());
        let _ = first.shutdown(std::net::Shutdown::Write);
        exited([first]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn killing_the_server_cannot_repeat_a_live_writer() {
        let (home, _, listener) = prepare(false).await;
        let mut server = launch_server(&home);
        let writers = ready(&listener).await;
        server.child.kill().await.unwrap();

        // The writers hold their locks until the sockets are closed or the OS ends them.
        let (db, workflows) = home.open().await;
        assert_eq!(workflows.run_due().await, None);
        let runs = workflows.list(Default::default()).await.unwrap();
        assert_eq!(runs.len(), 1);
        let run = &runs[0];
        assert_eq!(run.status, Status::Paused);
        assert!(run.resumes_at.is_none());
        let next = start(&workflows, "cut", json!({})).await;
        assert_eq!(
            workflows.get(&next).await.unwrap().run.detail.as_deref(),
            Some("queue cut")
        );
        workflows.cancel(&next, None).await.unwrap();
        assert_eq!(home.log(), ["began"]);
        workflows.close().await;
        db.close().await.unwrap();
        for connection in &writers {
            let _ = connection.shutdown(std::net::Shutdown::Write);
        }
        exited(writers);
        std::fs::write(home.file("go"), "").unwrap();
        let (_db, workflows) = home.open().await;
        home.clock.advance(Duration::from_secs(86_400));
        assert_eq!(workflows.run_due().await, None);
        assert_eq!(
            workflows.get(&run.run_id).await.unwrap().run.status,
            Status::Paused
        );
        workflows.resume(&run.run_id).await.unwrap();
        ended(&workflows, &run.run_id, Status::Completed).await;
        assert_eq!(home.log(), ["began", "began", "ran"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn interrupted_cleanup_can_be_retried_without_reopening_a_cancelled_run() {
        let (home, _, listener) = prepare(true).await;
        let (db, workflows) = home.open().await;
        let id = start(&workflows, "cut", json!({})).await;
        workflows
            .cancel(&id, Some("done".to_owned()))
            .await
            .unwrap();
        let connections = ready(&listener).await;
        workflows.close().await;
        exited(connections);
        db.close().await.unwrap();

        std::fs::write(home.file("go"), "").unwrap();
        let (_db, workflows) = home.open().await;
        assert_eq!(workflows.run_due().await, None);
        let paused = workflows.get(&id).await.unwrap();
        assert_eq!(paused.run.status, Status::Paused);
        assert_eq!(paused.run.ended_at, None);
        assert!(paused.run.resumes_at.is_none());
        assert_eq!(home.log(), ["began"]);
        workflows.resume(&id).await.unwrap();
        let done = ended(&workflows, &id, Status::Cancelled).await;
        assert_eq!(done.run.detail.as_deref(), Some("done"));
        assert!(!open_step(&done, "hold"));
        assert_eq!(home.log(), ["began", "began", "ran"]);
    }

    pub(super) fn restart(orderly: bool) {
        let first = runtime();
        let (home, id, connections) = first.block_on(async {
            let (home, _, listener) = prepare(false).await;
            let (_db, workflows) = home.open().await;
            let id = start(&workflows, "cut", json!({})).await;
            let connections = ready(&listener).await;
            if orderly {
                workflows.close().await;
                drop(lock(home.file("parent")));
                #[cfg(windows)]
                drop(lock(home.file("child")));
                exited(connections);
                (home, id, None)
            } else {
                (home, id, Some(connections))
            }
        });
        // On Windows a leaked writer can itself keep runtime shutdown waiting on a pipe.
        let shutdown = std::thread::spawn(move || drop(first));
        if let Some(connections) = connections {
            exited(connections);
        }
        shutdown.join().unwrap();
        std::fs::write(home.file("go"), "").unwrap();
        runtime().block_on(async {
            let (_db, workflows) = home.open().await;
            assert_eq!(workflows.run_due().await, None);
            let paused = workflows.get(&id).await.unwrap();
            assert_eq!(paused.run.status, Status::Paused);
            assert!(paused.run.resumes_at.is_none());
            assert!(paused.run.detail.unwrap().contains("safe to retry"));
            assert_eq!(home.log(), ["began"]);
            workflows.resume(&id).await.unwrap();
            ended(&workflows, &id, Status::Completed).await;
        });
        assert_eq!(home.log(), ["began", "began", "ran"]);
    }

    #[tokio::test]
    async fn dropping_the_command_does_not_need_another_runtime_turn() {
        let (_home, input, listener) = prepare(false).await;
        let mut command = Box::pin(run(input));
        let connections = tokio::select! {
            result = &mut command => panic!("command ended early: {result:?}"),
            connections = ready(&listener) => connections,
        };
        drop(command);
        // No other task can run on this thread until after the assertion.
        exited(connections);
    }

    #[tokio::test]
    async fn a_successful_command_can_leave_a_program_running() {
        let (home, input, listener) = prepare(false).await;
        std::fs::write(home.file("detach"), "").unwrap();
        assert_eq!(run(input).await.unwrap().code, Some(0));
        let [parent, mut child] = ready(&listener).await;
        child.write_all(b"x").unwrap();
        let mut byte = [0];
        child.read_exact(&mut byte).unwrap();
        assert_eq!(byte, *b"x");
        exited([parent, child]);
    }
}

#[test]
fn a_command_cut_off_by_a_restart_waits_for_explicit_resume() {
    writers::restart(false);
}

#[test]
fn closing_reaps_a_command_before_restart() {
    writers::restart(true);
}

#[tokio::test(flavor = "multi_thread")]
async fn branches_loops_children_and_results() {
    let child = "name: child\ninput: { type: object, required: [n] }\n\
                 steps:\n  - { id: s, set: { title: \"child ${{ input.n }}\" }, if: \"${{ true }}\" }\n\
                 result: ${{ input.n }}\n";
    let fail = if cfg!(windows) { "exit /b 1" } else { "exit 1" };
    let parent = format!(
        "name: parent
steps:
  - {{ id: list, run: 'echo [1,2,3]', output: json }}
  - id: each
    each: ${{{{ steps.list.output }}}}
    max_parallel: 3
    steps:
      - {{ id: one, invoke: child, input: {{ n: '${{{{ item }}}}' }} }}
  - parallel:
      - {{ id: left, run: {} }}
      - steps:
          - {{ id: right, run: {} }}
          - {{ id: after, run: {} }}
  - id: again
    repeat: 3
    until: ${{{{ attempt == 2 }}}}
    steps:
      - {{ id: try, run: '{fail}', allow_failure: true }}
  - {{ id: not, if: '${{{{ false }}}}', run: {} }}
result:
  each: ${{{{ to_json(steps.each.output) }}}}
  skipped: ${{{{ steps.not.outcome }}}}
",
        // Windows lets only one of two commands at a time write to a file.
        "'echo left>> left'",
        note("right"),
        note("after"),
        note("never")
    );
    let home = Home::new(&[("parent.yaml", &parent), ("child.yaml", child)]);
    let (_db, workflows) = home.open().await;
    let run = start(&workflows, "parent", json!({})).await;
    let detail = ended(&workflows, &run, Status::Completed).await;
    let result = detail.run.result.unwrap().to_string();
    assert!(result.contains("[1,2,3]"), "{result}");
    assert!(result.contains("skipped"), "{result}");
    let log = home.log();
    let at = |word: &str| log.iter().position(|l| l == word).unwrap();
    assert!(at("right") < at("after"));
    assert_eq!(log.len(), 2, "{log:?}");
    let left = std::fs::read_to_string(home.file("left")).unwrap();
    assert_eq!(left.trim(), "left");
    let children = detail.children.unwrap();
    assert_eq!(children.len(), 3);
    assert!(children.iter().any(|c| c.title == "child 2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn retries_wait_their_delay_and_a_failure_pauses_until_resumed() {
    // Fails until the file `ready` is there.
    let test = if cfg!(windows) {
        "if not exist ready (echo try>> log & exit /b 7)"
    } else {
        "test -f ready || { echo try>> log; exit 7; }"
    };
    let yaml = format!(
        "resume_after: [1h]\nsteps:\n  - {{ id: t, run: '{test}', retry: {{ times: 1, delay: 30s }} }}\n"
    );
    let home = Home::new(&[("flaky.yaml", &yaml)]);
    let (db, workflows) = home.open().await;
    let run = start(&workflows, "flaky", json!({})).await;
    until(&workflows, &run, "the first failure", |d| {
        d.steps[0].detail.is_some()
    })
    .await;
    // Not before its time.
    workflows.close().await;
    db.close().await.unwrap();
    let (_db, workflows) = home.open().await;
    assert!(workflows.run_due().await.is_some());
    assert_eq!(home.log().len(), 1);
    home.clock.advance(Duration::from_secs(30));
    workflows.run_due().await;
    let paused = until(&workflows, &run, "the pause", |d| {
        d.run.status == Status::Paused
    })
    .await;
    assert_eq!(home.log().len(), 2);
    assert!(paused.run.detail.unwrap().contains("code 7"));
    assert!(paused.run.resumes_at.is_some());
    std::fs::write(home.file("ready"), "").unwrap();
    // The wake lands between selecting due runs and looking up the next deadline.
    home.clock
        .advance_after_next_read(Duration::from_secs(3600));
    assert_eq!(
        workflows.run_due().await.map(vanish_workflows::time::iso),
        paused.run.resumes_at
    );
    workflows.run_due().await;
    ended(&workflows, &run, Status::Completed).await;
    assert_eq!(workflows.run_due().await, None, "nothing left to wake for");
}

#[tokio::test]
async fn resuming_does_not_repeat_writes_from_an_allowed_failure() {
    let (writer, condition) = if cfg!(windows) {
        (
            "echo once>> log & exit /b 7",
            "if not exist ready exit /b 1",
        )
    } else {
        ("echo once >> log; exit 7", "test -f ready")
    };
    let yaml = format!(
        "steps:\n  - {{ id: write, run: '{writer}', allow_failure: true }}\n  - {{ id: check, run: '{condition}' }}\n"
    );
    let home = Home::new(&[("once.yaml", &yaml)]);
    let (_db, workflows) = home.open().await;
    let run = start(&workflows, "once", json!({})).await;
    until(&workflows, &run, "the failed check", |d| {
        d.run.status == Status::Paused
    })
    .await;
    std::fs::write(home.file("ready"), "").unwrap();
    workflows.resume(&run).await.unwrap();
    ended(&workflows, &run, Status::Completed).await;
    assert_eq!(home.log(), ["once"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn questions_take_one_answer_and_sleeps_and_timeouts_follow_the_clock() {
    let yaml = "asks: { ship: Ship it? }
steps:
  - id: ok
    ask: Ship ${{ input.tag }}?
    kind: ship
    choices: [yes, { value: no, require_reason: true }]
  - { id: nap, sleep: 5m }
  - { id: ci, wait: {}, timeout: 1h }
result: ${{ steps.ok.output.choice }} ${{ steps.ci.outcome }}
";
    let home = Home::new(&[("ship.yaml", yaml)]);
    let (_db, workflows) = home.open().await;
    let run = start(&workflows, "ship", json!({ "tag": "v1" })).await;
    until(&workflows, &run, "the question", |d| open_step(d, "ok")).await;
    let asked = workflows.questions().await.unwrap();
    assert_eq!(asked[0].request["title"], "Ship v1?");
    assert_eq!(asked[0].request["choices"], json!(["yes", "no"]));
    let answer = |choice: &str| {
        support::input::<wire::WorkflowAnswerInput>(
            json!({ "runId": run, "name": "ok", "choice": choice }),
        )
    };
    let refused = workflows.answer(answer("no"), None, None).await;
    assert_eq!(
        refused.unwrap_err().to_string(),
        "\"no\" needs a reason. Send one with the answer."
    );
    workflows.answer(answer("yes"), None, None).await.unwrap();
    until(&workflows, &run, "the sleep", |d| open_step(d, "nap")).await;
    assert!(workflows.questions().await.unwrap().is_empty());
    home.clock.advance(Duration::from_secs(300));
    workflows.run_due().await;
    until(&workflows, &run, "the wait", |d| open_step(d, "ci")).await;
    home.clock.advance(Duration::from_secs(3600));
    workflows.run_due().await;
    let done = ended(&workflows, &run, Status::Completed).await;
    assert_eq!(done.run.result, Some(json!("yes timeout")));
    let events = &home.host.seen.lock().unwrap().events;
    assert!(
        events
            .iter()
            .any(|e| matches!(e.kind, RunEventKind::NeedsInput { .. }))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_is_asked_again_for_a_result_and_a_dead_turn_is_tried_once_more() {
    let yaml = "steps:
  - id: review
    agent: Review it.
    project: app
    returns: { type: object, required: [ok], properties: { ok: { type: boolean } } }
result: ${{ steps.review.output.ok }}
";
    let home = Home::new(&[("review.yaml", yaml)]);
    let completed = |output: Option<Value>| AgentEnd::Completed {
        output,
        reply: "done".to_owned(),
    };
    home.host.seen.lock().unwrap().ends.extend([
        completed(None),
        completed(Some(json!({ "ok": "yes" }))),
        completed(Some(json!({ "ok": true }))),
        AgentEnd::Failed("the provider died".to_owned()),
        AgentEnd::Failed("the provider died".to_owned()),
    ]);
    let (_db, workflows) = home.open().await;
    let run = start(&workflows, "review", json!({})).await;
    ended(&workflows, &run, Status::Completed).await;
    {
        let seen = home.host.seen.lock().unwrap();
        let keys: Vec<&str> = seen.agents.iter().map(|a| a.key.as_str()).collect();
        let base = format!("{run}/review/0");
        assert_eq!(
            keys,
            [
                base.clone(),
                format!("{base}/correct/1"),
                format!("{base}/correct/2")
            ]
        );
        assert!(seen.agents[1].brief.contains("vanish_submit_output"));
        assert_eq!(
            seen.agents[1].thread_id,
            Some(vanish_contracts::ThreadId::new("thread-1").unwrap())
        );
    }
    let second = start(&workflows, "review", json!({})).await;
    let paused = until(&workflows, &second, "the pause", |d| {
        d.run.status == Status::Paused
    })
    .await;
    assert!(
        paused
            .run
            .detail
            .unwrap()
            .contains("cut short: the provider died")
    );
    assert_eq!(
        paused.run.resumes_at, None,
        "an agent failure waits for a person"
    );
    assert_eq!(home.host.seen.lock().unwrap().agents.len(), 5);
}

/// Its chat is there: without the computer the correction would look for it here.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_on_another_computer_is_asked_again_there() {
    let yaml = "steps:
  - { id: far, agent: Look., project: app, environment: laptop, returns: { type: object } }
";
    let home = Home::new(&[("far.yaml", yaml)]);
    let completed = |output: Option<Value>| AgentEnd::Completed {
        output,
        reply: String::new(),
    };
    let ends = [completed(None), completed(Some(json!({})))];
    home.host.seen.lock().unwrap().ends.extend(ends);
    let (_db, workflows) = home.open().await;
    let run = start(&workflows, "far", json!({})).await;
    let done = ended(&workflows, &run, Status::Completed).await;
    assert_eq!(done.steps[0].environment_id.as_deref(), Some("laptop"));
    let seen = home.host.seen.lock().unwrap();
    let places: Vec<_> = seen
        .agents
        .iter()
        .map(|a| a.environment.as_deref())
        .collect();
    assert_eq!(places, [Some("laptop"), Some("laptop")]);
}

/// A lost launch reply and a lost stop reply are different cuts through the same cancellation.
#[tokio::test]
async fn cancellation_follows_the_original_agent_launch_across_restart() {
    use support::Stop;
    use tokio::sync::{mpsc, oneshot};
    use vanish_workflows::host::{AgentLaunch, AgentTurn};

    enum Reply {
        Pending,
        Answered,
        Late,
        Lost,
    }

    for delivery in [Reply::Pending, Reply::Answered, Reply::Late, Reply::Lost] {
        let yaml = "steps:\n  - { id: far, agent: Look., environment: laptop, project: one }\n";
        let home = Home::new(&[("far.yaml", yaml)]);
        let (sent, started) = oneshot::channel();
        let (reply, held) = oneshot::channel();
        let (stops, mut requests) = mpsc::unbounded_channel();
        {
            let mut seen = home.host.seen.lock().unwrap();
            seen.started = Some(sent);
            seen.reply = Some(held);
            seen.stops = Some(stops);
            seen.hold_stop = true;
        }
        let (db, workflows) = home.open().await;
        let run = start(&workflows, "far", json!({})).await;
        let within = Duration::from_secs(10);
        let start = tokio::time::timeout(within, started)
            .await
            .unwrap()
            .unwrap();
        let key = format!("{run}/far/0");
        assert_eq!(start.key, key);
        let by_key = Stop::Launch(AgentLaunch {
            key: key.clone(),
            environment: Some("laptop".to_owned()),
            thread_id: None,
        });
        let by_turn = Stop::Turn(AgentTurn {
            thread_id: "thread-1".to_owned(),
            turn_id: key,
            environment_id: Some("laptop".to_owned()),
        });
        let mut reply = Some(reply);
        let answered = matches!(delivery, Reply::Answered);
        let late = matches!(delivery, Reply::Late);
        if answered {
            reply.take().unwrap().send(()).unwrap();
            until(&workflows, &run, "the launch reply", |d| {
                d.steps[0].thread_id.is_some()
            })
            .await;
        } else if matches!(delivery, Reply::Lost) {
            drop(reply.take());
            until(&workflows, &run, "the failed launch", |d| {
                d.run.status == Status::Paused
            })
            .await;
        }
        workflows.cancel(&run, None).await.unwrap();
        workflows.cancel(&run, None).await.unwrap();
        if !matches!(delivery, Reply::Lost) {
            assert!(start.cancelled.load(std::sync::atomic::Ordering::Acquire));
        }
        let first = tokio::time::timeout(within, requests.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&first, if answered { &by_turn } else { &by_key });
        if late {
            reply.take().unwrap().send(()).unwrap();
            assert_eq!(
                tokio::time::timeout(within, requests.recv())
                    .await
                    .unwrap()
                    .unwrap(),
                by_turn
            );
        }
        workflows.close().await;
        db.close().await.unwrap();

        // Even a changed file and a disabled scheduler cannot lose or redirect the old stop.
        std::fs::write(home.file("far.yaml"), yaml.replace("laptop", "desktop")).unwrap();
        {
            let mut seen = home.host.seen.lock().unwrap();
            seen.hold_stop = false;
            seen.off = true;
        }
        let (db, workflows) = home.open().await;
        assert_eq!(workflows.run_due().await, None);
        let retry = tokio::time::timeout(within, requests.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retry, if answered || late { by_turn } else { by_key });
        // The run gate follows the completed stop's database commit.
        workflows.reload().await.unwrap();
        let left: i64 = db
            .read(|c| {
                Ok::<_, vanish_db::Error>(c.query_row(
                    "SELECT COUNT(*) FROM workflow_agent_stops",
                    [],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(left, 0);
        assert_eq!(home.host.seen.lock().unwrap().agents.len(), 1);
        assert!(requests.try_recv().is_err());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn places_in_a_pool_and_concurrency_are_kept_and_cancelling_gives_them_back() {
    let yaml = "concurrency: 2
on_end: { run: 'echo gone>> log' }
steps:
  - { id: hold, wait: {}, pool: { name: one, limit: 1 } }
";
    let home = Home::new(&[("lock.yaml", yaml)]);
    let (_db, workflows) = home.open().await;
    let first = start(&workflows, "lock", json!({})).await;
    let second = start(&workflows, "lock", json!({})).await;
    let third = start(&workflows, "lock", json!({})).await;
    until(&workflows, &first, "the first place", |d| {
        open_step(d, "hold")
    })
    .await;
    let waiting = until(&workflows, &second, "a place", |d| d.steps.len() == 2).await;
    assert!(!open_step(&waiting, "hold"));
    assert_eq!(waiting.steps.last().unwrap().ahead, Some(1.0));
    let queued = workflows.get(&third).await.unwrap().run;
    assert_eq!(queued.detail.as_deref(), Some("queue lock"));
    let reason = Some("not needed".to_owned());
    workflows.cancel(&first, reason).await.unwrap();
    ended(&workflows, &first, Status::Cancelled).await;
    until(&workflows, &second, "the freed place", |d| {
        open_step(d, "hold")
    })
    .await;
    until(&workflows, &third, "the freed slot", |d| {
        d.run.detail.as_deref() != Some("queue lock")
    })
    .await;
    let started = Instant::now();
    while home.log() != ["gone"] {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "on_end did not run"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn schedules_skip_what_was_missed_by_too_much() {
    // Berlin is UTC+2 in July: 12:30 there is 10:30 UTC.
    let yaml = "on: { daily: '12:30' }\nsteps:\n  - { id: a, run: 'echo fired>> log' }\n";
    let home = Home::new(&[("daily.yaml", yaml)]);
    let (_db, workflows) = home.open().await;
    let due = |at: &str| Some(at.parse().unwrap());
    assert_eq!(workflows.run_due().await, due("2026-07-01T10:30:00Z"));
    home.clock.set("2026-07-01T10:39:00Z");
    assert_eq!(workflows.run_due().await, due("2026-07-02T10:30:00Z"));
    let runs = workflows.list(Default::default()).await.unwrap();
    assert_eq!(runs.len(), 1, "nine minutes late still runs");
    ended(&workflows, &runs[0].run_id, Status::Completed).await;
    // Off for two days and back at midnight: nothing runs.
    home.clock.set("2026-07-03T22:00:00Z");
    assert_eq!(workflows.run_due().await, due("2026-07-04T10:30:00Z"));
    assert_eq!(workflows.list(Default::default()).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_step_becoming_due_during_the_pass_still_has_a_deadline() {
    let home = Home::new(&[("nap.yaml", "steps:\n  - { id: a, sleep: 1m }\n")]);
    let (_db, workflows) = home.open().await;
    assert_eq!(workflows.run_due().await, None);
    let run = start(&workflows, "nap", json!({})).await;
    home.clock.advance_after_next_read(Duration::from_secs(61));
    let due = "2026-07-01T10:01:00Z".parse().unwrap();
    assert_eq!(workflows.run_due().await, Some(due));
    assert_eq!(workflows.run_due().await, None);
    ended(&workflows, &run, Status::Completed).await;
}

#[tokio::test]
async fn a_removed_schedule_no_longer_wakes_the_timer() {
    let late = "on: { daily: '18:00' }\nsteps:\n  - { id: a, wait: {} }\n";
    let early = "on: { daily: '13:00' }\nsteps:\n  - { id: a, wait: {} }\n";
    let home = Home::new(&[("late.yaml", late), ("early.yaml", early)]);
    let (_db, workflows) = home.open().await;
    let due = |at: &str| Some(at.parse().unwrap());
    assert_eq!(workflows.run_due().await, due("2026-07-01T11:00:00Z"));
    // A bad file keeps old trigger rows around until a successful reload.
    std::fs::remove_file(home.file("early.yaml")).unwrap();
    std::fs::write(home.file("bad.yaml"), "steps: [").unwrap();
    workflows.reload().await.unwrap();
    assert_eq!(workflows.run_due().await, due("2026-07-01T16:00:00Z"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_webhook_starts_one_run_per_delivery() {
    let yaml = "on: { webhook: { name: gh } }
steps:
  - { id: a, set: { title: '${{ input.json.who }} ${{ input.headers[\"x-github-delivery\"] }}' } }
";
    let home = Home::new(&[("hooked.yaml", yaml)]);
    let (db, workflows) = home.open().await;
    let tasks = ScheduledTasks::open(
        db,
        home.host.clone(),
        Arc::new(home.clock.clone()),
        Arc::new(Notify::new()),
    )
    .await
    .unwrap();
    let hook = workflows.hooks().await.unwrap().remove(0);
    let mut parts = hook.path.trim_start_matches("/api/hooks/").split('/');
    let (id, token) = (parts.next().unwrap(), parts.next().unwrap());
    let request = |token: &str, delivery: &str| HookHttpRequest {
        hook_id: id.replace("%2E", "."),
        token: token.to_owned(),
        method: "POST".to_owned(),
        path: format!("/api/hooks/{id}"),
        query: String::new(),
        headers: [("X-GitHub-Delivery".to_owned(), delivery.to_owned())].into(),
        body: br#"{"who":"ada"}"#.to_vec(),
    };
    let first = handle_hook(&tasks, &workflows, request(token, "d1")).await;
    let again = handle_hook(&tasks, &workflows, request(token, "d1")).await;
    let other = handle_hook(&tasks, &workflows, request(token, "d2")).await;
    let wrong = handle_hook(&tasks, &workflows, request("nope", "d3")).await;
    assert_eq!((first.status, wrong.status), (202, 404), "{:?}", first.body);
    assert_eq!(first.body, again.body);
    assert_ne!(first.body, other.body);
    let run = first.body["runId"].as_str().unwrap();
    let done = ended(&workflows, run, Status::Completed).await;
    assert_eq!(done.run.title, "ada d1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_file_keeps_its_last_good_version_and_says_where() {
    let good = "steps:\n  - { id: a, wait: {} }\n";
    let home = Home::new(&[("w.yaml", good)]);
    let (_db, workflows) = home.open().await;
    let watch = workflows.watch_files().unwrap();
    let mut changes = workflows.subscribe_changes();
    std::fs::write(
        home.file("w.yaml"),
        "steps:\n  - { id: a, wait: {} }\n  - { id: a, wait: {} }\n",
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(10), changes.changed())
        .await
        .unwrap()
        .unwrap();
    let files = workflows.definitions();
    let problem = &files.files[0].problems[0];
    assert_eq!(problem.line, Some(3.0), "{}", problem.message);
    assert_eq!(files.files[0].workflows, ["w"]);
    start(&workflows, "w", json!({})).await;
    drop(watch);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_one_timer_wakes_for_what_is_due_and_for_what_changes() {
    let home = Home::new(&[("nap.yaml", "steps:\n  - { id: a, sleep: 500ms }\n")]);
    let db = Database::open(home.dir.path().join("state.sqlite")).unwrap();
    let wake = Arc::new(Notify::new());
    let clock = Arc::new(SystemClock);
    let config = Config {
        directory: home.dir.path().join("workflows"),
    };
    let workflows = Workflows::open(
        db.clone(),
        home.host.clone(),
        clock.clone(),
        wake.clone(),
        config,
    )
    .await
    .unwrap();
    let tasks = ScheduledTasks::open(db, home.host.clone(), clock.clone(), wake.clone())
        .await
        .unwrap();
    let timer = tokio::spawn(run_timer(tasks, workflows.clone(), clock, wake));
    // Started after the timer went to sleep for good.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let run = start(&workflows, "nap", json!({})).await;
    ended(&workflows, &run, Status::Completed).await;
    timer.abort();
}

#[test]
fn every_example_in_the_workflow_skill_reads() {
    let text = include_str!("../../../../skills/vanish-workflows/SKILL.md");
    let blocks: Vec<&str> = text
        .split("```yaml\n")
        .skip(1)
        .map(|rest| rest.split("```").next().unwrap())
        .collect();
    let [example, whole, steps] = blocks.as_slice() else {
        panic!("{} blocks", blocks.len());
    };
    let source = whole.replace("steps: [...]\n", &format!("steps:\n{steps}"));
    assert!(source.len() > whole.len());
    for (name, source) in [("fix-tests", *example), ("release", source.as_str())] {
        if let Err(problem) = vanish_workflows::workflow::def::parse(source, name) {
            let line = source.lines().nth(problem.pos.line - 1).unwrap_or_default();
            panic!("{problem}: {line}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_start_signal_withdraw_and_cancel_each_other() {
    let waiter = "steps:
  - { id: go, wait: { channel: deploy }, returns: { type: string } }
  - { id: q, ask: Sure?, choices: [yes] }
  - { id: never, wait: {} }
result: ${{ steps.go.output }} ${{ steps.q.outcome }}
";
    let boss = "steps:
  - { id: a, start: waiter, key: one }
  - { id: b, start: waiter, key: two }
  - { id: tell, signal: { workflow: waiter, channel: deploy }, value: first }
  - { id: asked, wait: {} }
  - { id: unask, withdraw: { run: '${{ steps.a.output }}', name: q }, reason: moot }
  - { id: end-b, cancel: '${{ steps.b.output }}', reason: superseded }
  - { id: done, signal: { run: '${{ steps.a.output }}', wait: never }, value: 1 }
  - stop: Enough
";
    let home = Home::new(&[("waiter.yaml", waiter), ("boss.yaml", boss)]);
    let (_db, workflows) = home.open().await;
    let boss = start(&workflows, "boss", json!({})).await;
    until(&workflows, &boss, "its own wait", |d| open_step(d, "asked")).await;
    let runs = workflows.list(Default::default()).await.unwrap();
    let ids: Vec<String> = runs
        .into_iter()
        .filter(|r| r.workflow == "waiter")
        .map(|r| r.run_id)
        .collect();
    assert_eq!(ids.len(), 2);
    let mut asking = 0;
    for id in &ids {
        let detail = workflows.get(id).await.unwrap();
        asking += usize::from(open_step(&detail, "q"));
    }
    assert_eq!(asking, 1, "a signal to a channel reaches one run");
    let address = Address::Run {
        run_id: boss.clone(),
        wait: "asked".to_owned(),
    };
    workflows
        .signal(address, json!(true), Signal::default())
        .await
        .unwrap();
    let done = ended(&workflows, &boss, Status::Stopped).await;
    assert_eq!(done.run.detail.as_deref(), Some("Enough"));
    let mut statuses = Vec::new();
    for id in &ids {
        statuses.push(workflows.get(id).await.unwrap().run.status);
    }
    assert!(statuses.contains(&Status::Cancelled), "{statuses:?}");
    assert!(statuses.contains(&Status::Completed), "{statuses:?}");
}

fn reading(state: State, checks: &[CheckStatus]) -> Result<Arc<Detail>, vanish_github::Error> {
    let checks = checks.iter().map(|status| Check {
        status: *status,
        ..Check::default()
    });
    Ok(Arc::new(Detail {
        pull_request: PullRequest {
            number: 3,
            state,
            title: "Fix it".to_owned(),
            url: "https://github.com/o/n/pull/3".to_owned(),
            ..PullRequest::default()
        },
        checks: checks.collect(),
        ..Detail::default()
    }))
}

const PULL: &str = "steps:
  - { id: pr, wait_pull_request: { repository: o/n, number: 3 }, until: UNTIL }
  - stop: ${{ steps.pr.output.state }} ${{ steps.pr.output.checks }} ${{ steps.pr.output.url }}
";

#[tokio::test]
async fn a_pending_wait_keeps_the_gitea_instance_for_restart() {
    let source = PULL.replace("UNTIL", "merged").replace(
        "{ repository: o/n, number: 3 }",
        "'http://forge.test:3000/Team/Tea/Acme/Kit/pulls/42/files#diff'",
    );
    let home = Home::new(&[("review.yaml", &source)]);
    let (db, workflows) = home.open().await;
    let run = start(&workflows, "review", json!({})).await;
    let record = db
        .read(move |conn| {
            let sql =
                "SELECT record FROM workflow_steps WHERE run_id = ?1 AND name = 'pr' AND open = 1";
            Ok::<String, vanish_db::Error>(conn.query_row(sql, [run], |row| row.get(0))?)
        })
        .await
        .unwrap();
    let row: Value = serde_json::from_str(&record).unwrap();
    assert_eq!(row["state"]["host"], "http://forge.test:3000/Team/Tea");
    assert_eq!(row["state"]["repository"], "Acme/Kit");
    assert_eq!(row["state"]["number"], 42);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_for_a_pull_request_follows_it_to_its_end() {
    let home = Home::new(&[
        ("merged.yaml", &PULL.replace("UNTIL", "merged")),
        ("checks.yaml", &PULL.replace("UNTIL", "checks")),
    ]);
    let (_db, workflows) = home.open().await;
    let mut runs = Vec::new();
    for (i, workflow) in ["merged", "checks"].into_iter().enumerate() {
        runs.push(start(&workflows, workflow, json!({})).await);
        assert_eq!(
            workflows.run_due().await,
            None,
            "the host reads, no timer does"
        );
        workflows.run_due().await;
        until_followed(&home, i + 1).await;
    }
    let pulls = home.host.seen.lock().unwrap().pulls.clone();
    assert_eq!(pulls.len(), 2, "each wait follows once");
    assert_eq!(pulls[0].0, PullRef::new("github.com", "o/n", 3));
    for (_, readings) in &pulls {
        readings
            .send(reading(State::Open, &[CheckStatus::Pending]))
            .unwrap();
        readings
            .send(reading(State::Open, &[CheckStatus::Success]))
            .unwrap();
    }
    let done = ended(&workflows, &runs[1], Status::Stopped).await;
    let url = "https://github.com/o/n/pull/3";
    assert_eq!(done.run.detail, Some(format!("open passing {url}")));
    assert_eq!(
        workflows.get(&runs[0]).await.unwrap().run.status,
        Status::Waiting
    );

    pulls[0].1.send(reading(State::Merged, &[])).unwrap();
    let done = ended(&workflows, &runs[0], Status::Stopped).await;
    assert_eq!(done.run.detail, Some(format!("merged none {url}")));
    workflows.run_due().await;
    assert!(
        pulls.iter().all(|(_, readings)| readings.is_closed()),
        "nobody follows any more"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_checks_for_two_minutes_are_none_also_after_a_restart() {
    let home = Home::new(&[("checks.yaml", &PULL.replace("UNTIL", "checks"))]);
    let (db, workflows) = home.open().await;
    let run = start(&workflows, "checks", json!({})).await;
    workflows.run_due().await;
    until_followed(&home, 1).await;
    let readings = home.host.seen.lock().unwrap().pulls[0].1.clone();
    readings.send(reading(State::Open, &[])).unwrap();
    // Since when there are none is kept with the step.
    let deadline = Instant::now() + Duration::from_secs(10);
    let is_noted = || async {
        let noted = "SELECT EXISTS (SELECT 1 FROM workflow_steps WHERE record LIKE '%Since\":1%')";
        let read = move |conn: &vanish_db::rusqlite::Connection| {
            Ok::<bool, vanish_db::Error>(conn.query_row(noted, [], |row| row.get(0))?)
        };
        db.read(read).await.unwrap()
    };
    while !is_noted().await {
        assert!(
            Instant::now() < deadline,
            "the missing checks were not noted"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    workflows.close().await;
    drop(workflows);

    home.clock.advance(Duration::from_secs(3 * 60));
    let (_db, workflows) = home.open().await;
    workflows.run_due().await;
    until_followed(&home, 2).await;
    let readings = home.host.seen.lock().unwrap().pulls[1].1.clone();
    readings.send(reading(State::Open, &[])).unwrap();
    let done = ended(&workflows, &run, Status::Stopped).await;
    let detail = done.run.detail.unwrap();
    assert!(detail.starts_with("open none "), "{detail}");
}

async fn until_followed(home: &Home, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while home.host.seen.lock().unwrap().pulls.len() < count {
        assert!(Instant::now() < deadline, "nobody follows the pull request");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// What the idle service costs: nothing is due, so the timer is not armed.
#[tokio::test]
async fn an_idle_service_has_nothing_to_wake_for() {
    let home = Home::new(&[("w.yaml", "steps:\n  - { id: a, wait: {} }\n")]);
    let (_db, workflows) = home.open().await;
    assert_eq!(workflows.run_due().await, None);
}

/// A client that shows the runs costs nothing while workflows are off, and sees them once they
/// are on.
#[tokio::test(start_paused = true)]
async fn a_list_of_runs_waits_while_workflows_are_off() {
    let home = Home::new(&[]);
    let (_db, workflows) = home.open().await;
    home.host.seen.lock().unwrap().off = true;
    let mut watcher = workflows.watch(false);
    assert!(watcher.next().await.unwrap().is_err());
    let again = tokio::time::timeout(Duration::from_secs(60), watcher.next()).await;
    assert!(again.is_err(), "asked again without a change");
    home.host.seen.lock().unwrap().off = false;
    workflows.settings_changed();
    assert!(watcher.next().await.unwrap().is_ok());
}
