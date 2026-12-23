//! The process runner against real commands: the behaviors of `processRunner.test.ts`.
// Clippy allows these in tests, but not in their helper functions.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanish_terminal::process::{
    OutputMode, RunError, RunInput, TimeoutBehavior, process_table, run,
};

fn shell(script: &str) -> RunInput {
    if cfg!(windows) {
        RunInput {
            command: "powershell.exe".into(),
            args: ["-NoProfile", "-Command", script]
                .map(str::to_owned)
                .to_vec(),
            ..RunInput::default()
        }
    } else {
        RunInput {
            command: "/bin/sh".into(),
            args: ["-c", script].map(str::to_owned).to_vec(),
            ..RunInput::default()
        }
    }
}

#[tokio::test]
async fn returns_both_streams_the_exit_code_and_stdin() {
    let mut input = if cfg!(windows) {
        shell(
            "$in = [Console]::In.ReadToEnd(); [Console]::Out.Write(\"got $in\"); \
             [Console]::Error.Write('warn'); exit 3",
        )
    } else {
        shell("printf 'got %s' \"$(cat)\"; printf warn >&2; exit 3")
    };
    input.stdin = Some(b"hi".to_vec());
    input.env = vec![("VANISH_UNUSED".into(), Some("1".into()))];
    let output = run(input).await.unwrap();
    assert_eq!(output.stdout, "got hi");
    assert_eq!(output.stderr, "warn");
    assert_eq!(output.code, Some(3));
    assert!(!output.timed_out && !output.stdout_truncated && !output.stdout_invalid_utf8);
}

#[tokio::test]
async fn runs_a_shell_command_line_as_written() {
    let input = RunInput {
        command: if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }.into(),
        args: vec!["echo \"a b\" && echo two".into()],
        shell: true,
        ..RunInput::default()
    };
    let output = run(input).await.unwrap();
    let expected = if cfg!(windows) {
        "\"a b\" \r\ntwo\r\n"
    } else {
        "a b\ntwo\n"
    };
    assert_eq!(output.stdout, expected);
}

#[tokio::test]
async fn words_spawn_failures_and_limits_like_the_original() {
    let missing = RunInput {
        command: "vanish-no-such-program".into(),
        ..RunInput::default()
    };
    let error = run(missing).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "Failed to spawn process 'vanish-no-such-program'"
    );

    let seen = Arc::new(Mutex::new(0));
    let counted = Arc::clone(&seen);
    let mut big = if cfg!(windows) {
        shell(
            "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); \
             [Console]::Out.Write(([char]0xe9).ToString() * 50000)",
        )
    } else {
        shell("yes é | head -n 50000 | tr -d '\\n'")
    };
    big.max_output_bytes = 11;
    big.output_mode = OutputMode::Truncate;
    big.truncated_marker = "[cut]".into();
    big.on_stdout_chunk = Some(Box::new(move |c| *counted.lock().unwrap() += c.len()));
    let output = run(big).await.unwrap();
    assert!(output.stdout_truncated && output.stdout.ends_with("[cut]"));
    assert!(!output.stdout_invalid_utf8);
    // The sink sees everything, also what is not kept.
    assert!(*seen.lock().unwrap() > 1000);

    let mut limited = shell("echo 0123456789012345678901234567890123456789");
    limited.max_output_bytes = 8;
    let error = run(limited).await.unwrap_err();
    assert!(
        matches!(error, RunError::OutputLimit { max_bytes: 8, .. }),
        "{error}"
    );
    assert!(error.to_string().contains("exceeding the 8 byte limit"));
}

/// Starts a grandchild, reports its id, then waits far longer than the test allows.
fn with_grandchild(pid: &Arc<Mutex<String>>) -> RunInput {
    let mut input = if cfg!(windows) {
        shell(
            "$p = Start-Process ping.exe -ArgumentList '-n','120','127.0.0.1' \
             -WindowStyle Hidden -PassThru; [Console]::Out.Write(\"$($p.Id):\"); \
             Start-Sleep 120",
        )
    } else {
        shell("sleep 120 & printf '%s:' $!; wait")
    };
    let pid = Arc::clone(pid);
    input.on_stdout_chunk = Some(Box::new(move |chunk| {
        pid.lock()
            .unwrap()
            .push_str(&String::from_utf8_lossy(chunk));
    }));
    input
}

async fn gone(reported: &Mutex<String>) {
    let pid: u32 = reported
        .lock()
        .unwrap()
        .trim_end_matches(':')
        .parse()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while process_table().unwrap().iter().any(|p| p.pid == pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("process {pid} is still running"));
}

#[tokio::test]
async fn a_timeout_ends_the_whole_tree() {
    let pid = Arc::default();
    let mut input = with_grandchild(&pid);
    input.timeout = Duration::from_secs(8);
    let error = run(input).await.unwrap_err();
    assert!(
        error.to_string().ends_with("timed out after 8000ms"),
        "{error}"
    );
    gone(&pid).await;

    let mut quiet = if cfg!(windows) {
        shell("Start-Sleep 60")
    } else {
        shell("sleep 60")
    };
    quiet.timeout = Duration::from_millis(100);
    quiet.timeout_behavior = TimeoutBehavior::TimedOutResult;
    let output = run(quiet).await.unwrap();
    assert!(output.timed_out && output.code.is_none() && output.stdout.is_empty());
}

#[tokio::test]
async fn a_dropped_run_ends_the_whole_tree() {
    let pid = Arc::<Mutex<String>>::default();
    let task = tokio::spawn(run(with_grandchild(&pid)));
    tokio::time::timeout(Duration::from_secs(30), async {
        while !pid.lock().unwrap().ends_with(':') {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    gone(&pid).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn ends_the_providers_a_dead_server_left_behind() {
    use std::os::unix::process::ExitStatusExt;
    use vanish_terminal::process::OwnedProcesses;

    let state = tempfile::tempdir().unwrap();
    let read = |path: &str| std::fs::read_to_string(path).unwrap().trim().to_owned();
    let boot = read("/proc/sys/kernel/random/boot_id");
    let host = read("/proc/sys/kernel/hostname");
    let started = |pid: u32| {
        let stat = read(&format!("/proc/{pid}/stat"));
        let fields = &stat[stat.rfind(')').unwrap() + 2..];
        format!("{boot}:{}", fields.split(' ').nth(19).unwrap())
    };
    let sleep = || {
        std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap()
    };
    let (mut left_behind, mut other) = (sleep(), sleep());
    let directory = state.path().join("provider-processes");
    std::fs::create_dir_all(&directory).unwrap();
    let record = |name: &str, pid: u32, start_time: String| {
        let record = serde_json::json!({
            "version": 1,
            "hostname": host,
            "stateDir": state.path(),
            // A server that is gone: this PID now has another start time.
            "owner": { "pid": std::process::id(), "startTime": "gone" },
            "processes": [{ "pid": pid, "startTime": start_time }],
        });
        std::fs::write(directory.join(name), record.to_string()).unwrap();
    };
    record("a.json", left_behind.id(), started(left_behind.id()));
    // A reused PID must not be signalled.
    record("b.json", other.id(), "another boot".into());

    let owned = OwnedProcesses::start(state.path()).await.unwrap();
    assert!(!owned.has_other_live_owner);
    assert_eq!(left_behind.wait().unwrap().signal(), Some(9));
    assert_eq!(other.try_wait().unwrap(), None);
    other.kill().unwrap();
    other.wait().unwrap();
    let registered = owned.register(std::process::id()).unwrap();
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    drop(registered);
    drop(owned);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
}
