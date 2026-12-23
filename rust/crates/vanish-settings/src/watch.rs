//! Told when a file or folder changes, also after it was replaced or its link moved
//! (`watchDirectoryReplacements.ts`).
//!
//! A watch follows a folder's inode, so the parents are watched too and the watches are set up
//! again when one of them now names something else. Only a path that is a link is also probed
//! once a second, because no watch sees its ancestors change.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use file_id::FileId;
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use tokio::sync::mpsc;

const SETTLE: Duration = Duration::from_millis(100);
const LINK_PROBE: Duration = Duration::from_secs(1);

/// Changes of one path. Dropping it ends the watch.
#[derive(Debug)]
pub struct Watch {
    changes: mpsc::Receiver<()>,
    task: tokio::task::JoinHandle<()>,
}

impl Watch {
    /// Waits for the next change. Changes close together arrive as one.
    pub async fn changed(&mut self) -> Option<()> {
        self.changes.recv().await
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// One folder to watch, and the entry in it that matters; `None` for anything in it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    directory: PathBuf,
    name: Option<OsString>,
}

fn entry(path: &Path) -> Option<Target> {
    Some(Target {
        directory: path.parent()?.to_path_buf(),
        name: Some(path.file_name()?.to_owned()),
    })
}

fn targets(path: &Path, folder: bool) -> Vec<Target> {
    let parent = path.parent();
    let mut targets: Vec<Target> = [Some(path), parent]
        .into_iter()
        .flatten()
        .filter_map(entry)
        .collect();
    let link = crate::files::resolve_link(path)
        .ok()
        .filter(|target| target != path);
    if let Some(target) = &link {
        targets.extend(entry(target));
        targets.extend(target.parent().and_then(entry));
    }
    if folder {
        targets.push(Target {
            directory: link.unwrap_or_else(|| path.to_path_buf()),
            name: None,
        });
    }
    targets.retain(|target| target.directory.is_dir());
    targets
}

/// What each target folder currently is.
fn identity(path: &Path, targets: &[Target]) -> Vec<(PathBuf, Option<FileId>)> {
    let mut seen: Vec<(PathBuf, Option<FileId>)> = targets
        .iter()
        .map(|target| {
            let id = file_id::get_file_id(&target.directory).ok();
            (target.directory.clone(), id)
        })
        .collect();
    let link = std::fs::read_link(path).ok();
    seen.push((
        link.unwrap_or_default(),
        file_id::get_file_id(path.parent().unwrap_or(path)).ok(),
    ));
    seen
}

struct Armed {
    _watcher: Option<RecommendedWatcher>,
    identity: Vec<(PathBuf, Option<FileId>)>,
}

fn arm(path: &Path, folder: bool, events: &mpsc::Sender<()>) -> Armed {
    let targets = targets(path, folder);
    let identity = identity(path, &targets);
    let wanted = targets.clone();
    let events = events.clone();
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let relevant = match event {
            // A lost event could have been ours.
            Err(_) => true,
            Ok(event) if event.need_rescan() => true,
            Ok(event) if event.kind.is_access() => false,
            Ok(event) => event.paths.iter().any(|changed| {
                wanted.iter().any(|target| match &target.name {
                    Some(name) => {
                        changed.file_name() == Some(name.as_os_str())
                            && changed.parent() == Some(&target.directory)
                    }
                    None => changed.starts_with(&target.directory),
                })
            }),
        };
        // A full channel already holds the news.
        if relevant {
            let _ = events.try_send(());
        }
    });
    let watcher = watcher.and_then(|mut watcher| {
        let mut watched: Vec<&Path> = Vec::new();
        for target in &targets {
            if !watched.contains(&target.directory.as_path()) {
                watched.push(&target.directory);
                watcher.watch(&target.directory, RecursiveMode::NonRecursive)?;
            }
        }
        Ok(watcher)
    });
    Armed {
        _watcher: watcher
            .inspect_err(|error| tracing::warn!(%error, "failed to watch for changes"))
            .ok(),
        identity,
    }
}

/// Watches the file at `path`. Edits made once this returns are seen.
#[must_use]
pub fn file(path: &Path) -> Watch {
    watch(path, false)
}

/// Watches the entries of the folder at `path`, which may not exist yet.
#[must_use]
pub fn folder(path: &Path) -> Watch {
    watch(path, true)
}

/// Must be called inside a tokio runtime.
fn watch(path: &Path, folder: bool) -> Watch {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let (events, mut raw) = mpsc::channel(1);
    let (changed, changes) = mpsc::channel(1);
    let mut armed = arm(&path, folder, &events);
    let task = tokio::spawn(async move {
        loop {
            let is_link = path.is_symlink();
            let event = tokio::select! {
                event = raw.recv() => event.is_some(),
                () = tokio::time::sleep(LINK_PROBE), if is_link => false,
                () = changed.closed() => return,
            };
            if event {
                tokio::time::sleep(SETTLE).await;
                while raw.try_recv().is_ok() {}
            }
            let now = identity(&path, &targets(&path, folder));
            let replaced = now != armed.identity;
            if replaced {
                armed = arm(&path, folder, &events);
            }
            if event || replaced {
                let _ = changed.try_send(());
            }
        }
    });
    Watch { changes, task }
}
