//! The process runner against real commands.
// Clippy allows these in tests, but not in their helper functions.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::Path;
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
    assert!(!output.timed_out);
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
    let output = run(big).await.unwrap();
    assert_eq!(output.stdout, "ééééé", "no half letter at the cut");

    let mut limited = shell("echo 0123456789012345678901234567890123456789");
    limited.max_output_bytes = 8;
    let error = run(limited).await.unwrap_err();
    assert!(
        matches!(error, RunError::OutputLimit { max_bytes: 8, .. }),
        "{error}"
    );
    assert!(error.to_string().contains("exceeding the 8 byte limit"));
}

/// Starts a grandchild, writes its id into a file, then waits far longer than the test allows.
fn with_grandchild(folder: &Path) -> RunInput {
    RunInput {
        cwd: Some(folder.to_owned()),
        ..if cfg!(windows) {
            shell(
                "$p = Start-Process ping.exe -ArgumentList '-n','120','127.0.0.1' \
                 -WindowStyle Hidden -PassThru; [IO.File]::WriteAllText(\"$PWD\\pid\", \"$($p.Id):\"); \
                 Start-Sleep 120",
            )
        } else {
            shell("sleep 120 & printf '%s:' $! >pid; wait")
        }
    }
}

fn reported(folder: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(folder.join("pid")).ok()?;
    text.strip_suffix(':')?.parse().ok()
}

async fn gone(pid: u32) {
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
    let folder = tempfile::tempdir().unwrap();
    let mut grandchild = None;
    // A busy computer takes long to start PowerShell.
    for seconds in [2, 10, 60] {
        let mut input = with_grandchild(folder.path());
        input.timeout = Duration::from_secs(seconds);
        let error = run(input).await.unwrap_err();
        let expected = format!("timed out after {seconds}000ms");
        assert!(error.to_string().ends_with(&expected), "{error}");
        grandchild = reported(folder.path());
        if grandchild.is_some() {
            break;
        }
    }
    gone(grandchild.unwrap()).await;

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
    let folder = tempfile::tempdir().unwrap();
    let task = tokio::spawn(run(with_grandchild(folder.path())));
    let pid = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(pid) = reported(folder.path()) {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    gone(pid).await;
}
