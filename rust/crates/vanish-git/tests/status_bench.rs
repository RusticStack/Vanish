//! The cost of status on a large repository, the port against the TypeScript original.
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

use serde_json::{Value, json};
use support::{Oracle, commit_all, git_env, run, write};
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

fn ts(oracle: &mut Oracle, op: &str, cwd: &Path) -> Value {
    let (method, options) = match op {
        "local" => ("statusDetailsLocal", json!({})),
        "localWithTotals" => (
            "statusDetailsLocal",
            json!({ "includeBranchChanges": true }),
        ),
        _ => ("statusDetailsRemote", json!({ "refreshUpstream": false })),
    };
    oracle.call(method, json!({ "cwd": cwd, "options": options }))
}

async fn rs(status: &Status, op: &str, cwd: &Path) -> Value {
    let cancel = CancellationToken::new();
    match op {
        "local" | "localWithTotals" => {
            let options = LocalOptions {
                include_branch_changes: op == "localWithTotals",
                ..LocalOptions::default()
            };
            json!({ "ok": status.local_details(cwd, &options, &cancel).await.unwrap() })
        }
        _ => {
            let options = RemoteOptions {
                without_refresh: true,
                ..RemoteOptions::default()
            };
            json!({ "ok": status.remote_details(cwd, &options, &cancel).await.unwrap() })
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
    let mut oracle =
        Oracle::start_script("status.mjs", &[]).expect("the TypeScript server and Node");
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
        // The first call of each side fills its caches.
        let started = Instant::now();
        let expected = ts(&mut oracle, op, &repo);
        let ts_first = started.elapsed();
        let started = Instant::now();
        let actual = rs(&status, op, &repo).await;
        let rs_first = started.elapsed();
        assert_eq!(actual, expected, "{op}");

        let (mut ts_times, mut rs_times) = (Vec::new(), Vec::new());
        let (mut ts_cpu, mut rs_cpu) = (0.0, 0.0);
        for index in 0..runs {
            // Alternate, so a busy moment does not fall on one side only.
            for side in [index % 2, (index + 1) % 2] {
                if side == 0 {
                    let before = oracle.call("usage", json!({}));
                    let started = Instant::now();
                    ts(&mut oracle, op, &repo);
                    ts_times.push(started.elapsed());
                    let after = oracle.call("usage", json!({}));
                    ts_cpu += after["ok"]["cpuMs"].as_f64().unwrap()
                        - before["ok"]["cpuMs"].as_f64().unwrap();
                } else {
                    let before = own_usage().0;
                    let started = Instant::now();
                    rs(&status, op, &repo).await;
                    rs_times.push(started.elapsed());
                    rs_cpu += own_usage().0 - before;
                }
            }
        }

        // Git processes of one call. Each side is counted on its second call in a row: its first
        // may refresh an index that the other side has rewritten since.
        oracle.call("trace", json!({ "directory": trace }));
        traced(&trace);
        eprintln!("{op} ts first:");
        ts(&mut oracle, op, &repo);
        let ts_cold = traced(&trace);
        eprintln!("{op} ts:");
        ts(&mut oracle, op, &repo);
        let ts_processes = traced(&trace);
        oracle.call("trace", json!({ "directory": null }));
        eprintln!("{op} rs cold:");
        rs(&counting, op, &repo).await;
        let rs_cold = traced(&trace);
        eprintln!("{op} rs:");
        rs(&counting, op, &repo).await;
        let rs_processes = traced(&trace);

        eprintln!(
            "{op}\n  ts first {} ms, then {}; {ts_processes} git processes ({ts_cold} first); own CPU {:.0} ms/call\n  \
             rs first {} ms, then {}; {rs_processes} git processes ({rs_cold} cold); own CPU {:.0} ms/call",
            ts_first.as_millis(),
            summary(&ts_times),
            ts_cpu / runs as f64,
            rs_first.as_millis(),
            summary(&rs_times),
            rs_cpu / runs as f64,
        );
    }
    let usage = oracle.call("usage", json!({}));
    eprintln!(
        "peak working set: ts {} KiB, rs {} KiB",
        usage["ok"]["peakRssKb"],
        own_usage().1
    );
    status.shutdown();
    counting.shutdown();
}
