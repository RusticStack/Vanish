//! Agents in scopes of the real systemd user manager, and without one.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};
use vanish_terminal::process::{AgentScopes, SUPERVISE_AGENT, WrapInput, supervise_agent};
use vanish_terminal::types::Env;

fn environment(systemd: bool) -> Env {
    std::env::vars()
        .filter(|(name, _)| systemd || name != "XDG_RUNTIME_DIR")
        .collect()
}

// This test binary takes the place of the server executable during supervised launches.
#[test]
#[ignore = "the private helper that another test starts"]
fn standalone_supervisor() -> std::process::ExitCode {
    let args: Vec<String> =
        serde_json::from_str(&std::env::var("VANISH_TEST_LAUNCH").unwrap()).unwrap();
    println!("starting the supervised agent");
    supervise_agent(args.into_iter().map(Into::into).collect()).unwrap()
}

struct Agent {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
    unit: Option<String>,
}

impl Agent {
    /// A shell script as the agent of `thread`.
    async fn start(scopes: &Arc<AgentScopes>, thread: &str, script: &str) -> Self {
        let mut wrapped = scopes
            .wrap(WrapInput {
                command: "sh".into(),
                args: vec!["-c".into(), script.into()],
                name: "test".into(),
                thread_id: Some(thread.into()),
                ..WrapInput::default()
            })
            .await;
        let mut command = Command::new(&wrapped.command);
        let supervised = wrapped.args.iter().position(|arg| arg == SUPERVISE_AGENT);
        if let Some(at) = supervised {
            command.env(
                "VANISH_TEST_LAUNCH",
                serde_json::to_string(&wrapped.args[at + 1..]).unwrap(),
            );
            wrapped.args.truncate(at);
            wrapped.args.extend(
                [
                    "--ignored",
                    "--exact",
                    "standalone_supervisor",
                    "--nocapture",
                ]
                .map(str::to_owned),
            );
        }
        let mut child = command
            .args(&wrapped.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        if supervised.is_some() {
            let header = async {
                while let Some(line) = lines.next_line().await.unwrap() {
                    if line.ends_with("starting the supervised agent") {
                        return;
                    }
                }
                panic!("supervisor failed to start")
            };
            tokio::time::timeout(Duration::from_secs(20), header)
                .await
                .unwrap();
        }
        Self {
            child,
            lines,
            unit: wrapped.unit,
        }
    }

    async fn line(&mut self) -> String {
        let line = tokio::time::timeout(Duration::from_secs(20), self.lines.next_line()).await;
        line.expect("the agent is silent")
            .unwrap()
            .expect("the agent has ended")
    }

    async fn go_on(&mut self) {
        self.child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"\n")
            .await
            .unwrap();
    }

    async fn end(&mut self) {
        tokio::time::timeout(Duration::from_secs(20), self.child.wait())
            .await
            .unwrap()
            .unwrap();
    }

    /// So that a kill does not need all memory of the computer.
    async fn limit_memory(&self) {
        let unit = self.unit.as_deref().unwrap();
        let limits = ["MemoryMax=40M", "MemorySwapMax=0"];
        let set = Command::new("systemctl")
            .args(["--user", "set-property", "--runtime", unit])
            .args(limits)
            .status();
        assert!(set.await.unwrap().success());
    }
}

fn runs(pid: &str) -> bool {
    let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    state
        .rsplit_once(')')
        .is_some_and(|(_, rest)| !rest.starts_with(" Z"))
}

async fn gone(pid: &str) {
    let look = async {
        while runs(pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let ended = tokio::time::timeout(Duration::from_secs(15), look).await;
    assert!(
        ended.is_ok(),
        "{}",
        std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap()
    );
}

/// Leaves the process group and the session, as a server does that an agent started.
const LEAVES_ONE: &str = "setsid sleep 300 >/dev/null 2>&1 & echo $!; read x";

async fn nothing_stays(scopes: &Arc<AgentScopes>, state: &Path, env: &Env) {
    let mut agent = Agent::start(scopes, "one", LEAVES_ONE).await;
    let left = agent.line().await;
    assert!(runs(&left));
    agent.go_on().await;
    agent.end().await;
    gone(&left).await;
    assert!(!scopes.oom_killed("one").await);

    // The server is killed; the next one on the same folder ends what it finds.
    let mut agent = Agent::start(scopes, "two", LEAVES_ONE).await;
    let left = agent.line().await;
    let _next = AgentScopes::start_in(state, env).await;
    agent.end().await;
    gone(&left).await;

    let mut agent = Agent::start(scopes, "three", LEAVES_ONE).await;
    let left = agent.line().await;
    scopes.shutdown().await;
    agent.end().await;
    gone(&left).await;
}

#[tokio::test]
async fn nothing_stays_of_an_agent_without_systemd() {
    let state = tempfile::tempdir().unwrap();
    let env = environment(false);
    let scopes = AgentScopes::start_in(state.path(), &env).await;
    assert!(!scopes.enabled());
    nothing_stays(&scopes, state.path(), &env).await;
}

#[tokio::test]
async fn a_scope_tells_who_ran_out_of_memory_and_leaves_nothing() {
    let state = tempfile::tempdir().unwrap();
    let env = environment(true);
    let scopes = AgentScopes::start_in(state.path(), &env).await;
    if !scopes.enabled() {
        assert!(
            std::env::var_os("VANISH_TEST_SCOPES").is_none(),
            "no systemd user manager"
        );
        println!("skipped: no systemd user manager that outlives a login");
        return;
    }
    nothing_stays(&scopes, state.path(), &env).await;

    // A tool that takes all memory is not the agent's end.
    let script = "echo ready; read x; tail /dev/zero; echo survived; read x";
    let mut agent = Agent::start(&scopes, "tool", script).await;
    assert_eq!(agent.line().await, "ready");
    // The scopes before it may still be listed: systemd removes them a moment after their end.
    let groups = scopes.control_groups().unwrap();
    let mut of_tool = groups
        .agents
        .iter()
        .filter(|group| group.thread_id.as_deref() == Some("tool"));
    let group = of_tool.next().unwrap();
    assert!(of_tool.next().is_none(), "{groups:?}");
    assert_eq!(group.agent, "test");
    assert!(Path::new("/sys/fs/cgroup").join(&group.path[1..]).is_dir());
    agent.limit_memory().await;
    agent.go_on().await;
    assert_eq!(agent.line().await, "survived");
    tokio::time::sleep(Duration::from_millis(300)).await;
    agent.go_on().await;
    agent.end().await;
    assert!(!scopes.oom_killed("tool").await);

    let mut agent = Agent::start(&scopes, "agent", "echo ready; read x; exec tail /dev/zero").await;
    assert_eq!(agent.line().await, "ready");
    agent.limit_memory().await;
    agent.go_on().await;
    agent.end().await;
    assert!(scopes.oom_killed("agent").await);
    scopes.clear("agent");
    assert!(!scopes.oom_killed("agent").await);
    scopes.shutdown().await;
}
