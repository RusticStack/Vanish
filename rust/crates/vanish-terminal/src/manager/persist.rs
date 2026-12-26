//! History files: one per terminal, written after a short pause in the output.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use super::session::Key;
use crate::history::{self, History, PersistCursor};

const DEBOUNCE: Duration = Duration::from_millis(250);
/// eCryptfs caps plaintext file names near 143 bytes, below the usual 255.
const MAX_FILENAME_BYTES: usize = 143;
const DEFAULT_TERMINAL_ID: &str = "term-1";

fn hashed(prefix: &str, id: &str) -> String {
    format!("{prefix}{}", URL_SAFE_NO_PAD.encode(Sha256::digest(id)))
}

fn thread_part(thread_id: &str) -> String {
    format!("terminal_{}", URL_SAFE_NO_PAD.encode(thread_id))
}

fn file_name(thread_id: &str, terminal_id: &str) -> String {
    let join = |thread: String, terminal: Option<String>| match terminal {
        Some(terminal) => format!("{thread}_{terminal}.log"),
        None => format!("{thread}.log"),
    };
    let named = terminal_id != DEFAULT_TERMINAL_ID;
    let encoded = join(
        thread_part(thread_id),
        named.then(|| URL_SAFE_NO_PAD.encode(terminal_id)),
    );
    if encoded.len() <= MAX_FILENAME_BYTES {
        return encoded;
    }
    join(
        hashed("terminal_sha256.", thread_id),
        named.then(|| hashed("", terminal_id)),
    )
}

struct Stored {
    history: History,
    cursor: Option<PersistCursor>,
    /// A closed terminal's history is never written again.
    closed: bool,
}

pub(crate) struct HistoryFile {
    path: PathBuf,
    stored: Mutex<Stored>,
}

impl HistoryFile {
    pub fn new(path: PathBuf, history: History) -> Self {
        Self {
            path,
            stored: Mutex::new(Stored {
                history,
                cursor: None,
                closed: false,
            }),
        }
    }

    fn stored(&self) -> MutexGuard<'_, Stored> {
        self.stored.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn value(&self) -> String {
        self.stored().history.value()
    }

    pub fn append(&self, data: &str) {
        self.stored().history.append(data);
    }

    pub fn clear(&self) {
        self.stored().history.clear();
    }

    pub fn close(&self) {
        self.stored().closed = true;
    }

    async fn write(self: Arc<Self>) {
        let update = {
            let mut stored = self.stored();
            if stored.closed {
                return;
            }
            let update = stored.history.persist_update(stored.cursor);
            if update.append && update.data.is_empty() {
                return;
            }
            // An append may partially succeed, so a failed one is retried from a full copy.
            stored.cursor = None;
            update
        };
        let file = Arc::clone(&self);
        let written = tokio::task::spawn_blocking(move || {
            history::write(&file.path, &update)?;
            file.stored().cursor = Some(update.cursor);
            Ok::<(), io::Error>(())
        })
        .await;
        if let Ok(Err(error)) = written {
            tracing::warn!(%error, path = %self.path.display(), "failed to persist terminal history");
        }
    }
}

#[derive(Default)]
pub(crate) struct Persist {
    logs_dir: PathBuf,
    /// Histories with output that may not be on disk yet.
    dirty: Mutex<HashMap<Key, Arc<HistoryFile>>>,
    /// Writes happen one at a time; distinct ids can share a file on a case-insensitive system.
    writing: tokio::sync::Mutex<()>,
}

impl Persist {
    pub fn new(logs_dir: PathBuf) -> Self {
        Self {
            logs_dir,
            ..Self::default()
        }
    }

    fn dirty(&self) -> MutexGuard<'_, HashMap<Key, Arc<HistoryFile>>> {
        self.dirty.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn path(&self, key: &Key) -> PathBuf {
        self.logs_dir.join(file_name(&key.0, &key.1))
    }

    /// Saves the history after the next pause.
    pub fn queue(self: &Arc<Self>, key: &Key, history: Arc<HistoryFile>) {
        let mut dirty = self.dirty();
        if dirty
            .get(key)
            .is_some_and(|existing| Arc::ptr_eq(existing, &history))
        {
            return;
        }
        let key = key.clone();
        if dirty.insert(key.clone(), history).is_some() {
            return;
        }
        drop(dirty);
        let persist = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(DEBOUNCE).await;
            persist.flush(&key).await;
        });
    }

    /// Writes what is queued for `key`; returns once earlier writes are done too.
    pub async fn flush(&self, key: &Key) {
        let _writing = self.writing.lock().await;
        let history = self.dirty().remove(key);
        if let Some(history) = history {
            history.write().await;
        }
    }

    pub async fn save(self: &Arc<Self>, key: &Key, history: Arc<HistoryFile>) {
        self.dirty().insert(key.clone(), history);
        let (persist, key) = (Arc::clone(self), key.clone());
        // Runs to the end even if the caller goes away; nothing else would write this entry.
        super::joined(tokio::spawn(async move { persist.flush(&key).await })).await;
    }

    pub async fn flush_where(&self, wanted: impl Fn(&Key) -> bool) {
        let keys: Vec<Key> = self.dirty().keys().filter(|k| wanted(k)).cloned().collect();
        for key in keys {
            self.flush(&key).await;
        }
    }

    pub async fn load(&self, key: &Key, max_lines: usize, max_bytes: usize) -> io::Result<History> {
        self.flush(key).await;
        let path = self.path(key);
        tokio::task::spawn_blocking(move || history::load(&path, max_lines, max_bytes))
            .await
            .map_err(io::Error::other)?
    }

    async fn remove(&self, wanted: impl Fn(&str) -> bool + Send + 'static) {
        let _writing = self.writing.lock().await;
        let directory = self.logs_dir.clone();
        let removed = tokio::task::spawn_blocking(move || {
            for entry in std::fs::read_dir(&directory)? {
                let entry = entry?;
                if entry.file_name().to_str().is_some_and(&wanted) {
                    remove_file(&entry.path());
                }
            }
            Ok::<(), io::Error>(())
        })
        .await;
        if let Ok(Err(error)) = removed {
            tracing::warn!(%error, "failed to delete terminal histories");
        }
    }

    pub async fn delete(&self, key: &Key) {
        let _writing = self.writing.lock().await;
        let path = self.path(key);
        let _ = tokio::task::spawn_blocking(move || remove_file(&path)).await;
    }

    pub async fn delete_thread(&self, thread_id: &str) {
        let parts = [
            thread_part(thread_id),
            hashed("terminal_sha256.", thread_id),
        ];
        self.remove(move |name| {
            parts.iter().any(|part| {
                name.strip_prefix(part.as_str())
                    .is_some_and(|rest| rest == ".log" || rest.starts_with('_'))
            })
        })
        .await;
    }
}

fn remove_file(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "failed to delete terminal history");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_history_files_like_the_original() {
        assert_eq!(file_name("thread-1", "term-1"), "terminal_dGhyZWFkLTE.log");
        assert_eq!(
            file_name("thread-1", "term-2"),
            "terminal_dGhyZWFkLTE_dGVybS0y.log"
        );
        let long = "x".repeat(120);
        let name = file_name(&long, "term-2");
        assert!(name.starts_with("terminal_sha256.") && name.len() <= MAX_FILENAME_BYTES);
    }
}
