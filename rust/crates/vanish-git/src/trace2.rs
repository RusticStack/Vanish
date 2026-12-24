//! Hook starts and finishes, read from git's Trace2 event file while the command runs.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use notify::{RecursiveMode, Watcher};
use serde_json::Value;
use tokio::sync::Notify;

/// A hook a command started or finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HookEvent {
    Started(String),
    Finished(HookFinished),
}

/// How one hook ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookFinished {
    pub hook_name: String,
    pub exit_code: Option<i64>,
    pub duration_ms: u64,
    /// Run by a Git that one of this command's hooks started, not by the command itself.
    pub nested: bool,
}

struct Running {
    hook_name: String,
    started: Instant,
    sid: Option<String>,
    nested: bool,
}

#[derive(Default)]
struct State {
    offset: u64,
    remainder: Vec<u8>,
    running: HashMap<String, Running>,
    // A hook is nested when its Git's session descends from one already seen (`<parent>/<child>`),
    // or when another session's hook is still running (a hook's Git that dropped the parent SID).
    // The first session is not assumed to be the command: a `git` wrapper may run Git first.
    seen_sids: HashSet<String>,
}

pub(crate) struct Trace2 {
    file: PathBuf,
    state: Mutex<State>,
    changed: Arc<Notify>,
    // Dropped before the directory it watches.
    _watcher: Option<notify::RecommendedWatcher>,
    _directory: tempfile::TempDir,
}

impl Trace2 {
    pub(crate) fn new() -> std::io::Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix(&format!("vanish-git-trace2-{}-", std::process::id()))
            .tempdir()?;
        let file = directory.path().join("events.json");
        std::fs::File::create(&file)?;
        let changed = Arc::new(Notify::new());
        let watcher = watch(directory.path(), Arc::clone(&changed))
            .inspect_err(|error| tracing::warn!(%error, "hook progress is only read at the end"))
            .ok();
        Ok(Self {
            file,
            state: Mutex::default(),
            changed,
            _watcher: watcher,
            _directory: directory,
        })
    }

    /// The value of `GIT_TRACE2_EVENT`.
    pub(crate) fn path(&self) -> &Path {
        &self.file
    }

    /// Completes after the file has changed.
    pub(crate) async fn changed(&self) {
        self.changed.notified().await;
    }

    /// Reports the events appended since the last call.
    pub(crate) fn drain(&self, report: &mut dyn FnMut(HookEvent)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let appended = read_from(&self.file, state.offset);
        let appended = match appended {
            Ok(appended) => appended,
            Err(error) => {
                tracing::warn!(%error, "could not read the git trace");
                return;
            }
        };
        if appended.is_empty() {
            return;
        }
        state.offset += appended.len() as u64;
        state.remainder.extend_from_slice(&appended);
        let Some(end) = state.remainder.iter().rposition(|&byte| byte == b'\n') else {
            return;
        };
        let rest = state.remainder.split_off(end + 1);
        let lines = std::mem::replace(&mut state.remainder, rest);
        for line in lines.split(|&byte| byte == b'\n') {
            handle(&mut state, line, report);
        }
    }

    /// Drains the file and the line it may end with.
    pub(crate) fn finish(&self, report: &mut dyn FnMut(HookEvent)) {
        self.drain(report);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let line = std::mem::take(&mut state.remainder);
        handle(&mut state, &line, report);
    }
}

fn watch(directory: &Path, changed: Arc<Notify>) -> notify::Result<notify::RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        // A read of the file is an event of its own on Linux and must not wake the reader.
        if event.is_ok_and(|event| !event.kind.is_access()) {
            changed.notify_one();
        }
    })?;
    watcher.watch(directory, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

fn read_from(file: &Path, offset: u64) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(file)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut appended = Vec::new();
    file.read_to_end(&mut appended)?;
    Ok(appended)
}

fn handle(state: &mut State, line: &[u8], report: &mut dyn FnMut(HookEvent)) {
    let line = line.trim_ascii();
    if line.is_empty() {
        return;
    }
    let Ok(Value::Object(record)) = serde_json::from_slice::<Value>(line) else {
        tracing::debug!("failed to parse a git trace line");
        return;
    };
    let text = |key: &str| record.get(key).and_then(Value::as_str);
    let sid = text("sid");
    if let Some(sid) = sid {
        state.seen_sids.insert(sid.to_owned());
    }
    let hook_name = text("hook_name")
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let child_id = match record.get("child_id") {
        Some(Value::Number(id)) => Some(id.to_string()),
        Some(Value::String(id)) => Some(id.clone()),
        _ => None,
    };
    let key = match (child_id, sid) {
        (Some(id), Some(sid)) => format!("{sid}\n{id}"),
        (Some(id), None) => id,
        (None, _) => match hook_name {
            Some(name) => name.to_owned(),
            None => return,
        },
    };
    let Some(name) = hook_name
        .map(str::to_owned)
        .or_else(|| state.running.get(&key).map(|hook| hook.hook_name.clone()))
    else {
        return;
    };
    match text("event") {
        Some("child_start") if text("child_class") == Some("hook") => {
            let nested = sid.is_some_and(|sid| {
                sid.match_indices('/')
                    .any(|(at, _)| state.seen_sids.contains(&sid[..at]))
            }) || state
                .running
                .values()
                .any(|hook| hook.sid.as_deref() != sid);
            state.running.insert(
                key,
                Running {
                    hook_name: name.clone(),
                    started: Instant::now(),
                    sid: sid.map(str::to_owned),
                    nested,
                },
            );
            report(HookEvent::Started(name));
        }
        Some("child_exit") => {
            if let Some(hook) = state.running.remove(&key) {
                report(HookEvent::Finished(HookFinished {
                    hook_name: hook.hook_name,
                    exit_code: record.get("code").and_then(Value::as_i64),
                    duration_ms: u64::try_from(hook.started.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    nested: hook.nested,
                }));
            }
        }
        _ => {}
    }
}
