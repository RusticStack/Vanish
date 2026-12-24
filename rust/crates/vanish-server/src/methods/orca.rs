//! Moving over from Orca: what is there, and taking it.

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;
use vanish_contracts::{
    Empty, OrcaChoices, OrcaError, OrcaImportProgress, OrcaScan, OrcaScanResult, methods as m,
};
use vanish_orca::{Error, Scan, ScanOptions};

use crate::host::orca::OrcaHost;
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

/// `None` without Orca on this computer.
async fn look() -> Result<Option<Scan>, OrcaError> {
    let options =
        ScanOptions::for_this_user().ok_or_else(|| failed("This account has no home folder."))?;
    match vanish_orca::scan(options).await {
        Ok(found) => Ok(Some(found)),
        Err(Error::NoOrca(_)) => Ok(None),
        Err(error) => Err(failed(error)),
    }
}

pub(super) async fn scan(server: Arc<Server>, _: Empty) -> Result<OrcaScanResult, OrcaError> {
    let Some(found) = look().await? else {
        return Ok(OrcaScanResult { scan: None });
    };
    let host = OrcaHost::open(server).await;
    let (present, removed) = vanish_orca::known(&found, &host).await.map_err(failed)?;
    let mut scan = OrcaScan::from(&found);
    (scan.present, scan.removed) = (present, removed);
    Ok(OrcaScanResult { scan: Some(scan) })
}

/// Ends with the stream: what was moved until then stays, and the next import goes on from there.
pub(super) async fn import(
    server: Arc<Server>,
    choices: OrcaChoices,
    mut out: Out<m::OrcaImport>,
) -> Result<(), End<OrcaError>> {
    let busy = || End::Failed(failed("An import is already running."));
    let _alone = server.orca.try_lock().map_err(|_| busy())?;
    let found = look().await.map_err(End::Failed)?;
    let found = found
        .ok_or_else(|| End::Failed(failed("Orca was not found on this computer.")))?;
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
