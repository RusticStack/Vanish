//! The cost of status on a large repository.
//!
//! `cargo test --release --test status_bench -- --ignored --nocapture`. `VANISH_BENCH_FILES`
//! and `VANISH_BENCH_RUNS` change the size.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "clippy.toml exempts test functions, not the helpers beside them"
)]

mod support;

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;
use support::{commit_all, git_env, run, write};
use tokio_util::sync::CancellationToken;
use vanish_git::status::{LocalOptions, RemoteOptions, Status};
use vanish_git::{Git, GitOptions};

const OPS: [&str; 3] = ["local", "localWithTotals", "remote"];

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// A clone of `files` files with a feature branch, 200 edits and 500 untracked files.
fn build(root: &Path, files: usize) {
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    run(&seed, &["init", "-q"]);
    for i in 0..files {
        write(
            &seed,
            &format!("src/d{:03}/f{i}.txt", i % 500),
            format!("file {i}\nsecond line\nthird line\n"),
        );
    }
    commit_all(&seed, "initial");
    run(root, &["clone", "-q", "seed", "repo"]);
    let repo = root.join("repo");
    run(&repo, &["checkout", "-q", "-b", "feature"]);
    for i in 0..50 {
        write(&repo, &format!("feature/f{i}.txt"), "feature\n");
    }
    commit_all(&repo, "feature");
    for i in (0..files).step_by((files / 200).max(1)).take(200) {
        write(&repo, &format!("src/d{:03}/f{i}.txt", i % 500), "changed\n");
    }
    for i in 0..500 {
        write(&repo, &format!("new{}/n{i}.txt", i % 5), "new\nfile\n");
    }
}

async fn read(status: &Status, op: &str, cwd: &Path) {
    let cancel = CancellationToken::new();
    match op {
        "local" | "localWithTotals" => {
            let options = LocalOptions {
                include_branch_changes: op == "localWithTotals",
                ..LocalOptions::default()
            };
            let details = status.local_details(cwd, &options, &cancel).await;
            assert!(details.unwrap().is_repo);
        }
        _ => {
            let options = RemoteOptions {
                without_refresh: true,
                ..RemoteOptions::default()
            };
            let details = status.remote_details(cwd, &options, &cancel).await;
            assert!(details.unwrap().is_repo);
        }
    }
}

fn new_status(trace: Option<&Path>) -> Status {
    let mut env: Vec<_> = git_env()
        .into_iter()
        .map(|(name, value)| (name, Some(value)))
        .collect();
    if let Some(trace) = trace {
        env.push(("GIT_TRACE2_EVENT".into(), Some(trace.into())));
    }
    let git = Git::new(GitOptions {
        ceiling_directory: None,
        env,
    });
    Status::new(git, Box::new(|| Duration::from_secs(30)))
}

/// The processes git traced since the last call. `VANISH_VERBOSE` lists them with their times.
fn traced(directory: &Path) -> usize {
    let mut count = 0;
    let mut listed = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if std::env::var_os("VANISH_VERBOSE").is_some() {
            let text = std::fs::read_to_string(&path).unwrap();
            let events = text
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok());
            let (mut started, mut argv, mut took) = (String::new(), String::new(), 0.0);
            for event in events {
                if event["event"] == "start" {
                    started = event["time"].as_str().unwrap_or_default().to_owned();
                    argv = event["argv"].to_string();
                }
                if event["event"] == "atexit" {
                    took = event["t_abs"].as_f64().unwrap_or_default();
                }
            }
            argv.truncate(220);
            listed.push(format!("    {started} {took:.2}s {argv}"));
        }
        std::fs::remove_file(path).unwrap();
        count += 1;
    }
    listed.sort();
    listed.iter().for_each(|line| eprintln!("{line}"));
    count
}

/// CPU milliseconds and peak working set of this process, without its children.
#[cfg(windows)]
fn own_usage() -> (f64, u64) {
    let script = format!(
        "$p = Get-Process -Id {}; '{{0}} {{1}}' -f \
         [int]$p.TotalProcessorTime.TotalMilliseconds, $p.PeakWorkingSet64",
        std::process::id()
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let mut fields = text
        .split_whitespace()
        .map(|field| field.parse::<u64>().unwrap());
    let cpu = fields.next().unwrap();
    (cpu as f64, fields.next().unwrap() / 1024)
}

#[cfg(not(windows))]
fn own_usage() -> (f64, u64) {
    let _ = Command::new("true");
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let after = stat.rsplit_once(") ").unwrap().1;
    let fields: Vec<u64> = after
        .split(' ')
        .map(|field| field.parse().unwrap_or(0))
        .collect();
    // utime and stime, in ticks of 10 ms.
    let cpu = (fields[11] + fields[12]) * 10;
    let peak = std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .unwrap();
    (cpu as f64, peak)
}

fn summary(times: &[Duration]) -> String {
    let mut sorted: Vec<u128> = times.iter().map(Duration::as_millis).collect();
    sorted.sort_unstable();
    format!(
        "median {} ms (min {}, max {})",
        sorted[sorted.len() / 2],
        sorted[0],
        sorted[sorted.len() - 1]
    )
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "builds a large repository and takes minutes"]
async fn status_cost_on_a_large_repository() {
    let files = setting("VANISH_BENCH_FILES", 50_000);
    let runs = setting("VANISH_BENCH_RUNS", 5);
    let temporary = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(temporary.path()).unwrap();
    eprintln!("building {files} files");
    build(&root, files);
    let repo = root.join("repo");
    run(&repo, &["status", "--porcelain"]);

    let trace = root.join("trace");
    std::fs::create_dir_all(&trace).unwrap();
    let status = new_status(None);
    let counting = new_status(Some(&trace));

    for op in OPS {
        // The first call fills the caches.
        let started = Instant::now();
        read(&status, op, &repo).await;
        let first = started.elapsed();
        let mut times = Vec::new();
        let before = own_usage().0;
        for _ in 0..runs {
            let started = Instant::now();
            read(&status, op, &repo).await;
            times.push(started.elapsed());
        }
        let cpu = own_usage().0 - before;

        traced(&trace);
        read(&counting, op, &repo).await;
        let cold = traced(&trace);
        read(&counting, op, &repo).await;
        let processes = traced(&trace);
        eprintln!(
            "{op}: first {} ms, then {}; {processes} git processes ({cold} cold); own CPU {:.0} ms/call",
            first.as_millis(),
            summary(&times),
            cpu / runs as f64,
        );
    }
    eprintln!("peak working set: {} KiB", own_usage().1);
    status.shutdown();
    counting.shutdown();
}
