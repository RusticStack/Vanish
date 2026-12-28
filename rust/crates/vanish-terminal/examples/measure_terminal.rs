//! Memory and CPU of the terminal service with 100 MB of output and with ten idle terminals:
//! `cargo run --release -p vanish-terminal --example measure_terminal [-- idle | <megabytes>]`.
//! Started as a terminal's shell (with `VANISH_EMIT` set) it is the program that writes.

use std::io::Write;
use std::time::{Duration, Instant};

use vanish_terminal::process::{RunInput, run};
use vanish_terminal::types::*;
use vanish_terminal::{Options, TerminalManager};

fn emit(megabytes: usize, report: &str) -> std::io::Result<()> {
    let mut block = String::new();
    for number in 0..160 {
        block.push_str(&format!(
            "\x1b[32m{number:08}\x1b[0m {}\r\n",
            "x".repeat(80)
        ));
    }
    let mut stdout = std::io::stdout().lock();
    let began = Instant::now();
    for _ in 0..megabytes * 1024 * 1024 / block.len() {
        stdout.write_all(block.as_bytes())?;
    }
    stdout.flush()?;
    std::fs::write(report, began.elapsed().as_millis().to_string())
}

/// Private bytes, resident bytes, peak resident bytes, CPU milliseconds and threads of this
/// process.
async fn usage() -> [f64; 5] {
    let pid = std::process::id();
    let input = if cfg!(windows) {
        let script = format!(
            "$p = Get-Process -Id {pid}; '{{0}} {{1}} {{2}} {{3}} {{4}}' -f $p.PrivateMemorySize64, \
             $p.WorkingSet64, $p.PeakWorkingSet64, [int]$p.TotalProcessorTime.TotalMilliseconds, \
             $p.Threads.Count"
        );
        RunInput {
            command: "powershell.exe".into(),
            args: vec!["-NoProfile".into(), "-Command".into(), script],
            ..RunInput::default()
        }
    } else {
        let script = format!(
            "awk '/^RssAnon|^VmRSS|^VmHWM|^Threads/ {{v[$1]=$2}} END \
             {{printf \"%d %d %d \", v[\"RssAnon:\"]*1024, v[\"VmRSS:\"]*1024, v[\"VmHWM:\"]*1024}}' \
             /proc/{pid}/status; awk -v hz=$(getconf CLK_TCK) '{{printf \"%d \", ($14+$15)*1000/hz; \
             print $20}}' /proc/{pid}/stat"
        );
        RunInput {
            command: "/bin/sh".into(),
            args: vec!["-c".into(), script],
            ..RunInput::default()
        }
    };
    let output = run(input).await.map(|o| o.stdout).unwrap_or_default();
    let mut values = output
        .split_whitespace()
        .map(|v| v.parse().unwrap_or(f64::NAN));
    std::array::from_fn(|_| values.next().unwrap_or(f64::NAN))
}

fn megabytes(bytes: f64) -> f64 {
    (bytes / 1024.0 / 1024.0 * 10.0).round() / 10.0
}

fn print(label: &str, [private, resident, peak, _, threads]: [f64; 5]) {
    println!(
        "{label}: private {} MB, resident {} MB, peak {} MB, {threads} threads",
        megabytes(private),
        megabytes(resident),
        megabytes(peak),
    );
}

fn attach(terminal: &str, cwd: &str, env: Vec<(String, String)>) -> AttachInput {
    AttachInput {
        observe: ObserveInput {
            thread_id: "measure".into(),
            terminal_id: terminal.into(),
            max_history_bytes: Some(512 * 1024),
            ..ObserveInput::default()
        },
        cwd: Some(cwd.into()),
        cols: Some(120),
        rows: Some(30),
        env: Some(env.into_iter().collect()),
        ..AttachInput::default()
    }
}

async fn flood(
    manager: &TerminalManager,
    directory: &str,
    size: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let report = format!("{directory}/emit-ms");
    let program = std::env::current_exe()?.to_string_lossy().into_owned();
    let env = vec![
        ("VANISH_TERMINAL_SHELL".into(), program),
        ("VANISH_EMIT".into(), size.to_string()),
        ("VANISH_REPORT".into(), report.clone()),
    ];
    let before = usage().await;
    let began = Instant::now();
    let mut stream = manager
        .attach(attach("flood", directory, env), "viewer")
        .await?;
    let (mut received, mut batches, mut resyncs) = (0usize, 0usize, 0usize);
    let mut exited = false;
    while !exited {
        for event in stream.next().await? {
            match event {
                AttachEvent::Snapshot { .. } => resyncs += 1,
                AttachEvent::Event(event) => match event.body {
                    EventBody::Output { data } => {
                        received += data.len();
                        batches += 1;
                    }
                    EventBody::Exited { .. } => exited = true,
                    _ => {}
                },
            }
        }
    }
    let elapsed = began.elapsed();
    let after = usage().await;
    println!(
        "{size} MB: program blocked {} ms, done in {} ms, server CPU {} ms; viewer got {} MB in \
         {batches} events, {} resyncs",
        std::fs::read_to_string(&report)?,
        elapsed.as_millis(),
        after[3] - before[3],
        megabytes(received as f64),
        resyncs.saturating_sub(1),
    );
    print("before the flood", before);
    print("after the flood", after);
    manager
        .close(CloseInput {
            thread_id: "measure".into(),
            ..CloseInput::default()
        })
        .await;
    Ok(())
}

async fn idle(
    manager: &TerminalManager,
    directory: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    let mut readers = Vec::new();
    for number in 0..10 {
        let env = vec![("VANISH_TERMINAL_SHELL".into(), shell.into())];
        let input = attach(&format!("term-{number}"), directory, env);
        let mut stream = manager.attach(input, "viewer").await?;
        readers.push(tokio::spawn(
            async move { while stream.next().await.is_ok() {} },
        ));
    }
    tokio::time::sleep(Duration::from_secs(10)).await;
    let before = usage().await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    let after = usage().await;
    println!("10 idle terminals: {} ms CPU in 60 s", after[3] - before[3]);
    print("10 idle terminals", after);
    for reader in readers {
        reader.abort();
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Ok(size) = std::env::var("VANISH_EMIT") {
        return Ok(emit(size.parse()?, &std::env::var("VANISH_REPORT")?)?);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let directory = tempfile::tempdir()?;
        let path = directory.path().to_string_lossy().into_owned();
        let manager = TerminalManager::start(Options::new(directory.path().join("logs")))?;
        print("started", usage().await);
        match std::env::args().nth(1).as_deref() {
            Some("idle") => idle(&manager, &path).await?,
            size => flood(&manager, &path, size.map_or(Ok(100), str::parse)?).await?,
        }
        manager.shutdown().await;
        Ok(())
    })
}
