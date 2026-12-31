//! Moving over from Orca, or from Claude Code and Codex themselves: what is there, and taking it.

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;
use vanish_contracts::{
    Empty, OrcaChoices, OrcaError, OrcaImportProgress, OrcaScan, OrcaScanResult, Rpc, methods as m,
};
use vanish_orca::{Error, Scan, ScanOptions};

use crate::host::orca::OrcaHost;
use crate::replay::Accounts;
use crate::rpc::{End, Out};
use crate::server::Server;

/// The least time between two events of an import.
const EVERY: Duration = Duration::from_millis(100);

fn failed(error: impl std::fmt::Display) -> OrcaError {
    OrcaError {
        tag: Default::default(),
        message: error.to_string(),
    }
}

#[derive(Clone, Copy)]
enum Source {
    Orca,
    /// The person's own Claude Code and Codex.
    Programs,
}

/// `None` when there is nothing of the kind on this computer.
async fn look(server: &Server, source: Source) -> Result<Option<Scan>, OrcaError> {
    // Away from real accounts, the folders of whoever runs this server are not read either.
    let mut options = match &server.whose {
        Accounts::Real => ScanOptions::for_this_user()
            .ok_or_else(|| failed("This account has no home folder."))?,
        Accounts::Fakes(_) => ScanOptions::below(server.environment.home.clone()),
        Accounts::Replay => ScanOptions::below(server.paths.base_dir.clone()),
    };
    let found = match source {
        Source::Orca => match vanish_orca::scan(options).await {
            Err(Error::NoOrca(_)) => Ok(None),
            found => found.map(Some),
        },
        Source::Programs => {
            let own = [&server.paths.base_dir, &server.records.worktrees_dir];
            options.scratch.extend(own.into_iter().cloned());
            vanish_orca::scan_programs(options).await
        }
    };
    found.map_err(failed)
}

pub(super) async fn scan(server: Arc<Server>, _: Empty) -> Result<OrcaScanResult, OrcaError> {
    scan_from(server, Source::Orca).await
}

pub(super) async fn scan_programs(
    server: Arc<Server>,
    _: Empty,
) -> Result<OrcaScanResult, OrcaError> {
    scan_from(server, Source::Programs).await
}

pub(super) async fn import(
    server: Arc<Server>,
    choices: OrcaChoices,
    out: Out<m::OrcaImport>,
) -> Result<(), End<OrcaError>> {
    import_from(server, Source::Orca, choices, out).await
}

pub(super) async fn import_programs(
    server: Arc<Server>,
    choices: OrcaChoices,
    out: Out<m::ProgramsImport>,
) -> Result<(), End<OrcaError>> {
    import_from(server, Source::Programs, choices, out).await
}

async fn scan_from(server: Arc<Server>, source: Source) -> Result<OrcaScanResult, OrcaError> {
    let Some(found) = look(&server, source).await? else {
        return Ok(OrcaScanResult { scan: None });
    };
    let host = OrcaHost::open(server).await;
    let (present, removed) = vanish_orca::known(&found, &host).await.map_err(failed)?;
    let mut scan = OrcaScan::from(&found);
    scan.recover_history = true;
    (scan.present, scan.removed) = (present, removed);
    Ok(OrcaScanResult { scan: Some(scan) })
}

/// Ends with the stream: what was moved until then stays, and the next import goes on from there.
async fn import_from<M: Rpc<Output = OrcaImportProgress>>(
    server: Arc<Server>,
    source: Source,
    choices: OrcaChoices,
    mut out: Out<M>,
) -> Result<(), End<OrcaError>> {
    let busy = || End::Failed(failed("An import is already running."));
    let _alone = server.orca.try_lock().map_err(|_| busy())?;
    let found = look(&server, source).await.map_err(End::Failed)?;
    let mut found = found.ok_or_else(|| {
        End::Failed(failed(match source {
            Source::Orca => "Orca was not found on this computer.",
            Source::Programs => "No chat of Claude Code or Codex was found on this computer.",
        }))
    })?;
    if let Some(keys) = &choices.reviewed {
        found
            .restrict_to(keys)
            .map_err(|error| End::Failed(failed(error)))?;
    }
    let host = OrcaHost::open(Arc::clone(&server)).await;

    let mut progress = OrcaImportProgress {
        done: 0,
        total: vanish_orca::total(&found) as u64,
        items: Vec::new(),
    };
    out.send(&progress).await?;
    let (sender, mut finished) = mpsc::unbounded_channel();
    let mut work = pin!(vanish_orca::apply(&found, &choices, &host, move |item| {
        // The receiver lives as long as the work.
        let _ = sender.send(item);
    }));
    let mut look = tokio::time::interval(EVERY);
    look.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut is_done = false;
    while !is_done {
        tokio::select! {
            () = &mut work => is_done = true,
            _ = look.tick() => {}
        }
        progress.items.clear();
        while let Ok(item) = finished.try_recv() {
            progress.items.push(item);
        }
        if !progress.items.is_empty() {
            progress.done += progress.items.len() as u64;
            out.send(&progress).await?;
        }
    }
    Ok(())
}
