//! What a screen shows before the connection is up: the list, the config and opened chats of the
//! last run. One folder per server.

mod budget;
#[cfg(test)]
mod tests;
pub(crate) use budget::{trim, under_pressure};

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::chat::{ChatData, Row};
use crate::chat_sync;
use crate::core::Core;
use crate::later::Later;
use crate::shell::{ProjectShell, ThreadShell};
use crate::{ChatKey, ServerConfig, ServerKey, SyncStatus};

/// Rows older than this are shown but asked for again in full.
const RESUME_WITHIN_MILLIS: i64 = 12 * 60 * 60 * 1000;
const FIRST_SAVE_AFTER: Duration = Duration::from_millis(500);
const SAVE_EVERY: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListFile<T = ThreadShell, P = ProjectShell> {
    saved_at: i64,
    server_version: String,
    sequence: u64,
    threads: Vec<T>,
    projects: Vec<P>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    later: Vec<Later>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChatFile {
    #[serde(default)]
    format: u8,
    server_version: String,
    sequence: u64,
    #[serde(default)]
    rows: Option<Arc<Vec<Row>>>,
    // Older clients must not resume a compact snapshot with an empty timeline.
    #[serde(rename = "records", alias = "projection")]
    projection: vanish_contracts::OrchestrationV2ThreadProjection,
    history_cursor: Option<String>,
    has_more_history: bool,
    latest_local_turn_ordinal: Option<u64>,
}

#[derive(Default)]
pub(crate) struct DiskCache {
    chats: budget::Files,
    lists: HashMap<ServerKey, (u64, Weak<ServerConfig>)>,
}

fn server_dir(root: &Path, key: &ServerKey) -> PathBuf {
    root.join(format!("s-{}", crate::http::encode(key.as_str())))
}

fn chat_path(root: &Path, key: &ChatKey) -> PathBuf {
    server_dir(root, &key.server).join(format!("t-{}.json", crate::http::encode(&key.thread)))
}

async fn read<T: serde::de::DeserializeOwned + Send + 'static>(
    core: &Core,
    path: PathBuf,
) -> Option<T> {
    // A missing or unreadable file only means there is nothing to show yet.
    let permit = core.cache_reads.clone().acquire_owned().await.ok()?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let text = std::fs::read_to_string(path).ok()?;
        vanish_contracts::json::from_str(&text).ok()
    })
    .await
    .ok()
    .flatten()
}

/// Use a fresh name even if a cancelled writer outlives its caller. The user's offline
/// commands are synced before acknowledgement. Display caches only need atomic replacement.
pub(crate) fn replace(path: &Path, bytes: &[u8], durable: bool) -> std::io::Result<()> {
    use std::io::Write as _;

    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("missing parent"))?;
    std::fs::create_dir_all(parent)?;
    let partial = parent.join(format!(".{}.partial", crate::new_id()));
    let mut file = std::fs::File::create_new(&partial)?;
    let result = (|| {
        file.write_all(bytes)?;
        if durable {
            file.sync_all()?;
        }
        drop(file);
        std::fs::rename(&partial, path)?;
        #[cfg(unix)]
        if durable {
            std::fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(partial);
    }
    result
}

fn encode(value: &impl Serialize) -> io::Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(io::Error::other)
}

async fn writing<T: Send + 'static>(
    write: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Option<T> {
    match tokio::task::spawn_blocking(write).await {
        Ok(Ok(value)) => return Some(value),
        Ok(Err(error)) => eprintln!("vanish-client: could not write the cache: {error}"),
        Err(error) => eprintln!("vanish-client: cache writer stopped: {error}"),
    }
    None
}

pub(crate) async fn restore_server(core: &Rc<Core>, key: &ServerKey) -> bool {
    let Some(generation) = core.with(|state| Some(state.servers.get(key)?.list_unsaved.clone()))
    else {
        return false;
    };
    let display = async {
        let root = core.settings.cache_dir.as_ref()?;
        let dir = server_dir(root, key);
        Some(tokio::join!(
            read::<ServerConfig>(core, dir.join("config.json")),
            read::<ListFile>(core, dir.join("shell.json")),
            read::<CursorFile>(core, dir.join("attention.json")),
        ))
    };
    let (display, saved) = tokio::join!(display, crate::later::load(core, key));
    let (config, mut list, cursor) = display.unwrap_or_default();
    let legacy = list
        .as_mut()
        .map(|list| std::mem::take(&mut list.later))
        .unwrap_or_default();
    let current = core.with(|state| {
        let Some((server, changes)) = state.server(key) else {
            return false;
        };
        if !Rc::ptr_eq(&server.list_unsaved, &generation) {
            return false;
        }
        // What was on screen or already notified needs no notification.
        server.attention_cursor = server
            .attention_cursor
            .max(cursor.map(|cursor| cursor.sequence))
            .max(list.as_ref().map(|list| list.sequence));
        if server.config.is_none()
            && let Some(mut config) = config
        {
            config.host_pressure = None;
            server.config = Some(Arc::new(config));
            changes.config = true;
        }
        if !server.shell.held
            && let Some(list) = list
        {
            let fresh = crate::time::now().epoch_millis() - list.saved_at < RESUME_WITHIN_MILLIS;
            server.shell.cached_version = Some(list.server_version);
            server
                .shell
                .load(list.sequence, list.threads, list.projects, changes);
            // Too old to resume: the rows stay on screen until the whole list arrives.
            server.shell.held = fresh;
            server.shell.current_at = list.saved_at;
        }
        if !server.later_dirty {
            match saved {
                Ok(Some(later)) => server.restore_later(later, changes),
                Ok(None) => {
                    server.later_dirty = !legacy.is_empty();
                    server.restore_later(legacy, changes);
                }
                Err(error) => {
                    server.shell.set_error(
                        Some(format!("Could not restore offline changes. {error}")),
                        changes,
                    );
                    server.later_error = Some(error);
                }
            }
        }
        true
    });
    if !current {
        return false;
    }
    if let Err(error) = crate::later::save(core, key).await {
        eprintln!("vanish-client: {error}");
    }
    core.with(|state| {
        state
            .servers
            .get(key)
            .is_some_and(|s| Rc::ptr_eq(&s.list_unsaved, &generation))
    })
}

/// Take the latest references only when the writer is available. Waiting callers hold no
/// payload, so several changes before the writer starts collapse into one revision.
pub(crate) async fn save_server(core: &Rc<Core>, key: &ServerKey) {
    let Some(root) = &core.settings.cache_dir else {
        return;
    };
    let mut disk = core.cache.clone().lock_owned().await;
    let snapshot = core.with(|state| {
        let server = state.servers.get(key)?;
        let config = server.config.as_ref()?;
        let sequence = server.shell.view.sequence;
        // Leave an older list intact until its pending choices have safely migrated.
        if !server.shell.held
            || server.later_dirty
            || server.later_error.is_some()
            || disk.lists.get(key).is_some_and(|(last, kept)| {
                *last == sequence && kept.ptr_eq(&Arc::downgrade(config))
            })
        {
            return None;
        }
        Some((
            config.clone(),
            server.shell.current_at,
            sequence,
            server.shell.base().clone(),
            server.shell.view.projects.clone(),
        ))
    });
    let Some((config, saved_at, sequence, threads, projects)) = snapshot else {
        return;
    };
    let dir = server_dir(root, key);
    let key = key.clone();
    writing(move || {
        let mut kept = ServerConfig::clone(&config);
        kept.host_pressure = None;
        let list = ListFile {
            saved_at,
            server_version: kept.environment.server_version.clone(),
            sequence,
            threads: threads.values().map(Arc::as_ref).collect(),
            projects: projects.values().map(Arc::as_ref).collect(),
            later: Vec::new(),
        };
        let config_bytes = encode(&kept)?;
        let list_bytes = encode(&list)?;
        drop(threads);
        drop(projects);
        replace(&dir.join("config.json"), &config_bytes, false)?;
        replace(&dir.join("shell.json"), &list_bytes, false)?;
        disk.lists.insert(key, (sequence, Arc::downgrade(&config)));
        Ok(())
    })
    .await;
}

/// Saves a changed list soon, then at most every few seconds.
pub(crate) async fn keep_server(core: Rc<Core>, key: ServerKey) {
    let Some(unsaved) = core.with(|state| Some(state.servers.get(&key)?.list_unsaved.clone()))
    else {
        return;
    };
    let mut mode = core.mode.subscribe();
    loop {
        unsaved.notified().await;
        for pause in [FIRST_SAVE_AFTER, SAVE_EVERY] {
            // Leaving the foreground saves at once, and leaves no timer behind.
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                _ = mode.wait_for(|mode| !mode.lists_live()) => {}
            }
            if pause == FIRST_SAVE_AFTER {
                save_server(&core, &key).await;
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CursorFile {
    sequence: u64,
}

/// Remembers which notifications were delivered, so a restart does not repeat them.
pub(crate) async fn save_cursor(core: &Core, key: &ServerKey) {
    let Some(root) = &core.settings.cache_dir else {
        return;
    };
    let disk = core.cache.clone().lock_owned().await;
    let cursor = core.with(|state| state.servers.get(key)?.attention_cursor);
    if let Some(sequence) = cursor {
        let path = server_dir(root, key).join("attention.json");
        writing(move || {
            let _guard = disk;
            replace(&path, &encode(&CursorFile { sequence })?, false)
        })
        .await;
    }
}

struct Restored {
    server_version: String,
    sequence: u64,
    data: Arc<ChatData>,
    cursor: Option<String>,
    has_more_history: bool,
    latest_local_turn_ordinal: Option<u64>,
    bytes: usize,
}

impl ChatFile {
    fn restore(self, bytes: usize) -> Option<Restored> {
        let mut data = ChatData::from_projection(self.projection);
        match (self.format, self.rows) {
            (0, None) => {}
            (1, Some(rows)) if data.rows.is_empty() => data.restore_rows(rows)?,
            _ => return None,
        }
        chat_sync::restored(&mut data);
        let sequence = if chat_sync::needs_snapshot(&data) {
            0
        } else {
            self.sequence
        };
        Some(Restored {
            server_version: self.server_version,
            sequence,
            data: Arc::new(data),
            cursor: self.history_cursor,
            has_more_history: self.has_more_history,
            latest_local_turn_ordinal: self.latest_local_turn_ordinal,
            bytes,
        })
    }
}

pub(crate) async fn restore_chat(core: &Rc<Core>, key: &ChatKey) {
    let Some(root) = &core.settings.cache_dir else {
        return;
    };
    let info = core.with(|state| {
        let server = state.servers.get(&key.server)?;
        let entry = server.chats.get(&key.thread)?;
        let version = server
            .config
            .as_ref()
            .map(|config| config.environment.server_version.clone());
        entry
            .data
            .is_none()
            .then(|| (entry.changed.clone(), version))
    });
    let Some((generation, version)) = info else {
        return;
    };
    let path = chat_path(root, key);
    let Ok(permit) = core.cache_reads.clone().acquire_owned().await else {
        return;
    };
    let thread = key.thread.clone();
    let Ok(Some(file)) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if std::fs::metadata(&path).ok()?.len() > budget::MAX_FILE {
            return None;
        }
        let text = std::fs::read_to_string(path).ok()?;
        let file: ChatFile = vanish_contracts::json::from_str(&text).ok()?;
        if file.projection.thread.id.as_str() != &*thread
            || version.is_some_and(|version| version != file.server_version)
        {
            return None;
        }
        file.restore(text.len())
    })
    .await
    else {
        return;
    };
    core.with(|state| {
        let incompatible = state
            .servers
            .get(&key.server)
            .and_then(|server| server.config.as_deref())
            .is_some_and(|config| config.environment.server_version != file.server_version);
        let Some((entry, changes)) = state.chat(key) else {
            return;
        };
        if incompatible || entry.data.is_some() || !Rc::ptr_eq(&generation, &entry.changed) {
            return;
        }
        entry.sequence = file.sequence;
        entry.cursor = file.cursor;
        entry.has_more_history = file.has_more_history;
        entry.latest_local_turn_ordinal = file.latest_local_turn_ordinal;
        entry.cached_bytes = file.bytes;
        entry.data = Some(file.data);
        entry.status = SyncStatus::Cached;
        *changes = crate::changes::ChatChanges::reset();
    });
}

pub(crate) async fn save_chat(core: &Rc<Core>, key: &ChatKey) {
    let Some(root) = core.settings.cache_dir.clone() else {
        return;
    };
    let mut disk = core.cache.clone().lock_owned().await;
    let snapshot = core.with(|state| {
        let server = state.servers.get(&key.server)?;
        let config = server.config.as_deref()?;
        let entry = server.chats.get(&key.thread)?;
        if !entry.unsaved || !entry.saveable() || entry.status == SyncStatus::Deleted {
            return None;
        }
        Some((
            config.environment.server_version.clone(),
            entry.data.as_ref()?.clone(),
            entry.sequence,
            entry.cursor.clone(),
            entry.has_more_history,
            entry.latest_local_turn_ordinal,
        ))
    });
    let Some((
        server_version,
        data,
        sequence,
        history_cursor,
        has_more_history,
        latest_local_turn_ordinal,
    )) = snapshot
    else {
        return;
    };
    let revision = Arc::downgrade(&data);
    let path = chat_path(&root, key);
    let saved = writing(move || {
        let file = ChatFile {
            format: 1,
            rows: Some(data.rows.clone()),
            projection: data.records_for_cache(),
            server_version,
            sequence,
            history_cursor,
            has_more_history,
            latest_local_turn_ordinal,
        };
        drop(data);
        let bytes = encode(&file)?;
        drop(file);
        if bytes.len() as u64 > budget::MAX_FILE {
            disk.chats.forget(&path);
            remove(&path)?;
        } else {
            replace(&path, &bytes, false)?;
            disk.chats.wrote(&root, path, bytes.len() as u64);
        }
        Ok(bytes.len())
    })
    .await;
    if let Some(bytes) = saved {
        core.with(|state| {
            if let Some((entry, _)) = state.chat(key)
                && entry.sequence == sequence
                && entry
                    .data
                    .as_ref()
                    .is_some_and(|data| revision.ptr_eq(&Arc::downgrade(data)))
            {
                entry.unsaved = false;
                entry.cached_bytes = bytes;
            }
        });
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub(crate) async fn remove_chat(core: &Rc<Core>, key: &ChatKey) {
    if let Some(root) = &core.settings.cache_dir {
        let path = chat_path(root, key);
        let mut disk = core.cache.clone().lock_owned().await;
        writing(move || {
            disk.chats.forget(&path);
            remove(&path)
        })
        .await;
    }
}

pub(crate) async fn remove_server(core: &Rc<Core>, key: &ServerKey) {
    if let Some(root) = &core.settings.cache_dir {
        let path = server_dir(root, key);
        let mut disk = core.cache.clone().lock_owned().await;
        if core.with(|state| state.servers.contains_key(key)) {
            return;
        }
        disk.lists.remove(key);
        writing(move || {
            disk.chats.forget(&path);
            match std::fs::remove_dir_all(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        })
        .await;
    }
}
