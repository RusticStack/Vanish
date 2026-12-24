//! Scans this PC and prints numbers only: no name, path, address or title. With `--programs` only
//! Claude Code's and Codex's own chats.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use vanish_contracts::OrcaScan;
use vanish_orca::{Continuation, Models, Provider, ScanOptions, read_history, scan, scan_programs};

fn count(rows: impl IntoIterator<Item = String>) -> BTreeMap<String, usize> {
    rows.into_iter().fold(BTreeMap::new(), |mut map, row| {
        *map.entry(row).or_default() += 1;
        map
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = ScanOptions::for_this_user().ok_or("no home folder")?;
    let started = Instant::now();
    let found = if std::env::args().any(|arg| arg == "--programs") {
        scan_programs(options).await?.ok_or("no chats")?
    } else {
        scan(options).await?
    };
    println!("scan: {:.2} s", started.elapsed().as_secs_f64());
    println!("orca {:?}", found.orca_version);
    println!(
        "accounts {:?}",
        count(found.accounts.iter().map(|a| format!(
            "{} {:?} default={}",
            a.provider.as_str(),
            a.access,
            a.key.ends_with(":default")
        )))
    );
    println!("servers {}", found.servers.len());
    println!(
        "projects {:?}",
        count(found.projects.iter().map(|p| format!(
            "fromChats={} hidden={} missing={}",
            p.from_chats, p.hidden, p.missing
        )))
    );
    println!(
        "worktrees {}",
        found
            .projects
            .iter()
            .map(|p| p.worktrees.len())
            .sum::<usize>()
    );
    println!(
        "chats {:#?}",
        count(found.chats.iter().map(|c| {
            let how = match &c.continuation {
                Continuation::HistoryOnly { reason } => reason.clone(),
                Continuation::Antigravity { app_data_dir, .. } => {
                    format!("resumable {app_data_dir}")
                }
                _ => "resumable".to_owned(),
            };
            format!(
                "{} open={} account={} {how}",
                c.provider.as_str(),
                c.open,
                c.account.is_some()
            )
        }))
    );
    for left in &found.left_out {
        println!(
            "left out: {} ({})",
            left.what.split(" on the server ").next().unwrap_or(""),
            left.reason
        );
    }
    println!("warnings {}", found.warnings.len());
    println!(
        "chats without a project {:?}",
        count(
            found
                .chats
                .iter()
                .filter(|c| c.project.is_none())
                .map(|c| c.provider.as_str().to_owned())
        )
    );

    let screen = OrcaScan::from(&found);
    println!(
        "on the wire: {} KiB, {} KiB of them for {} chats",
        serde_json::to_vec(&screen)?.len() / 1024,
        serde_json::to_vec(&screen.chats)?.len() / 1024,
        screen.chats.len()
    );
    if !std::env::args().any(|arg| arg == "--history") {
        return Ok(());
    }
    let models = Models::from_manifest(&std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../vanish-providers/model-manifest.json"
    ))?)?;
    for provider in [Provider::Antigravity, Provider::Codex, Provider::Claude] {
        let (mut named, mut leveled) = (0, 0);
        let started = Instant::now();
        let (mut messages, mut bytes, mut truncated, mut empty, mut failed) = (0, 0, 0, 0, 0);
        let mut slowest = Duration::ZERO;
        let chats: Vec<_> = found
            .chats
            .iter()
            .filter(|c| c.provider == provider)
            .collect();
        for chat in &chats {
            let one = Instant::now();
            match read_history(chat.provider, &chat.transcript, &models) {
                Ok(history) => {
                    named += usize::from(history.model.is_some());
                    leveled += usize::from(history.reasoning.is_some());
                    messages += history.messages.len();
                    bytes += history.messages.iter().map(|m| m.text.len()).sum::<usize>();
                    truncated += usize::from(history.truncated);
                    empty += usize::from(history.messages.is_empty());
                }
                Err(_) => failed += 1,
            }
            slowest = slowest.max(one.elapsed());
        }
        println!(
            "history of {} {}: {:.1} s, slowest {:.2} s, {messages} messages, {} KiB text, \
             {truncated} truncated, {empty} empty, {failed} failed, {named} with a model, \
             {leveled} with a level",
            chats.len(),
            provider.as_str(),
            started.elapsed().as_secs_f64(),
            slowest.as_secs_f64(),
            bytes / 1024
        );
    }
    Ok(())
}
