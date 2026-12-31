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
use vanish_contracts::EnvironmentId;

use crate::chat::{ChatData, Row};
use crate::chat_sync;
use crate::core::Core;
use crate::later::{Later, Saved};
use crate::shell::{ProjectShell, Projects, ThreadShell};
use crate::{ChatKey, ServerConfig, ServerKey, SyncStatus};

/// Rows older than this are shown but asked for again in full.
const RESUME_WITHIN_MILLIS: i64 = 12 * 60 * 60 * 1000;
const FIRST_SAVE_AFTER: Duration = Duration::from_millis(500);
const SAVE_EVERY: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListFile<T = ThreadShell, P = ProjectShell> {
    #[serde(default)]
    environment_id: Option<EnvironmentId>,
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
    environment_id: Option<EnvironmentId>,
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
    configs: HashMap<ServerKey, Weak<ServerConfig>>,
    lists: HashMap<ServerKey, SavedList>,
}

struct SavedList {
    version: String,
    sequence: u64,
    // Resolving a repository can replace projects without advancing the sequence.
    projects: Weak<Projects>,
}

fn server_dir(root: &Path, key: &ServerKey) -> PathBuf {
    root.join(format!("s-{}", crate::http::encode(key.as_str())))
}

fn chat_path(root: &Path, key: &ChatKey) -> PathBuf {
    server_dir(root, &key.server).join(format!("t-{}.json", crate::http::encode(&key.thread)))
}

/// Only one startup read can queue ahead of a newly opened chat. Once admitted, the
/// worker holds just its permit, so two reads can still run together.
async fn startup_permit(core: &Core) -> Option<tokio::sync::OwnedSemaphorePermit> {
    let _waiting = core.cache_queue.lock().await;
    core.cache_reads.clone().acquire_owned().await.ok()
}

async fn read<T: serde::de::DeserializeOwned + Send + 'static>(
    core: &Core,
    path: PathBuf,
) -> Option<T> {
    // A missing or unreadable file only means there is nothing to show yet.
    let permit = startup_permit(core).await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let text = std::fs::read_to_string(path).ok()?;
        vanish_contracts::json::from_str(&text).ok()
    })
    .await
    .ok()
    .flatten()
}

const DISPLAY_PARTIAL: &str = ".vanish-display.partial";

fn display_lock(parent: &Path) -> io::Result<std::fs::File> {
    std::fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join(".vanish-display.lock"))
}

/// A killed writer can leave one display fragment per server. The lock covers creation through
/// rename, even when a blocking worker outlives its caller. Pending changes use their own files.
pub(crate) fn replace(path: &Path, bytes: &[u8], durable: bool) -> std::io::Result<()> {
    use std::io::Write as _;

    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("missing parent"))?;
    std::fs::create_dir_all(parent)?;
    let lock;
    let partial = if durable {
        parent.join(format!(".{}.partial", crate::new_id()))
    } else {
        lock = display_lock(parent)?;
        lock.lock()?;
        parent.join(DISPLAY_PARTIAL)
    };
    let mut file = match std::fs::File::create_new(&partial) {
        Err(error) if !durable && error.kind() == io::ErrorKind::AlreadyExists => {
            remove(&partial)?;
            std::fs::File::create_new(&partial)?
        }
        result => result?,
    };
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
    let (config, list, cursor) = display.unwrap_or_default();
    let current = core.with(|state| {
        let Some((server, changes)) = state.server(key) else {
            return false;
        };
        if !Rc::ptr_eq(&server.list_unsaved, &generation) {
            return false;
        }
        let cached = config.as_ref().map(|c| &c.environment.environment_id);
        let journal = match &saved {
            Ok(Some(Saved::Bound(journal))) => Some(&journal.environment_id),
            _ => None,
        };
        // A pre-binding list beside its old config may be shown offline, never resumed.
        // An address or a version alone cannot identify any rows or wishes.
        let listed = list.as_ref().and_then(|list| list.environment_id.as_ref());
        let bound = journal
            .or(server.bound.as_ref())
            .or(cached)
            .or(listed)
            .cloned();
        let embedded = list.as_ref().is_some_and(|list| !list.later.is_empty());
        let mut list = list.filter(|list| {
            bound.is_some()
                && (list.environment_id == bound
                    || (list.environment_id.is_none() && cached == bound.as_ref()))
        });
        let legacy = list
            .as_mut()
            .map(|list| std::mem::take(&mut list.later))
            .unwrap_or_default();
        let needs_binding = journal.is_none() && bound.is_some();
        let config = config.filter(|c| Some(&c.environment.environment_id) == bound.as_ref());
        let cursor = cursor.filter(|cursor| bound.as_ref() == Some(&cursor.environment_id));
        server.bound = bound;
        // What was on screen or already notified needs no notification.
        server.attention_cursor = server
            .attention_cursor
            .max(cursor.map(|cursor| cursor.sequence))
            .max(
                list.as_ref()
                    .filter(|list| list.environment_id.is_some())
                    .map(|list| list.sequence),
            );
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
            let fresh = list.environment_id.is_some()
                && crate::time::now().epoch_millis() - list.saved_at < RESUME_WITHIN_MILLIS;
            server.shell.cached_version = Some(list.server_version);
            server
                .shell
                .load(list.sequence, list.threads, list.projects, changes);
            // Too old to resume: the rows stay on screen until the whole list arrives.
            server.shell.held = fresh;
            server.shell.current_at = list.saved_at;
        }
        if !server.later_dirty {
            let later = saved.and_then(|saved| match saved {
                Some(Saved::Bound(journal)) => Ok(journal.later),
                Some(Saved::Legacy(later)) if server.bound.is_none() && !later.is_empty() => Err(
                    "The old file does not identify its server. The changes remain on this device."
                        .to_owned(),
                ),
                Some(Saved::Legacy(later)) => Ok(later),
                None if embedded && legacy.is_empty() => Err(
                    "The old list does not identify its server. The changes remain on this device."
                        .to_owned(),
                ),
                None => Ok(legacy),
            });
            match later {
                Ok(later) => {
                    server.later_dirty = needs_binding && core.settings.state_dir.is_some();
                    server.restore_later(later, changes);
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
        // Leave an older list intact until its pending choices have safely migrated.
        if !server.shell.held
            || server.later_dirty
            || server.later_error.is_some()
            || server
                .shell
                .cached_version
                .as_ref()
                .is_some_and(|v| v != &config.environment.server_version)
        {
            return None;
        }
        let write_config = disk
            .configs
            .get(key)
            .is_none_or(|saved| !saved.ptr_eq(&Arc::downgrade(config)));
        let view = &server.shell.view;
        let version = &config.environment.server_version;
        let write_list = !disk.lists.get(key).is_some_and(|saved| {
            saved.sequence == view.sequence
                && &saved.version == version
                && saved.projects.ptr_eq(&Arc::downgrade(&view.projects))
        });
        (write_config || write_list).then(|| {
            (
                config.clone(),
                write_config,
                write_list.then(|| {
                    (
                        server.shell.current_at,
                        view.sequence,
                        server.shell.base().clone(),
                        view.projects.clone(),
                    )
                }),
            )
        })
    });
    let Some((config, write_config, list)) = snapshot else {
        return;
    };
    let dir = server_dir(root, key);
    let key = key.clone();
    writing(move || {
        let config_result = if write_config {
            let mut kept = ServerConfig::clone(&config);
            kept.host_pressure = None;
            encode(&kept)
                .and_then(|bytes| replace(&dir.join("config.json"), &bytes, false))
                .map(|()| {
                    disk.configs.insert(key.clone(), Arc::downgrade(&config));
                })
        } else {
            Ok(())
        };
        if let Some((saved_at, sequence, threads, projects)) = list {
            let revision = SavedList {
                version: config.environment.server_version.clone(),
                sequence,
                projects: Arc::downgrade(&projects),
            };
            let list = ListFile {
                environment_id: Some(config.environment.environment_id.clone()),
                saved_at,
                server_version: revision.version.clone(),
                sequence,
                threads: threads.values().map(Arc::as_ref).collect(),
                projects: projects.values().map(Arc::as_ref).collect(),
                later: Vec::new(),
            };
            let bytes = encode(&list)?;
            drop(threads);
            drop(projects);
            replace(&dir.join("shell.json"), &bytes, false)?;
            disk.lists.insert(key, revision);
        }
        config_result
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
#[serde(rename_all = "camelCase")]
struct CursorFile {
    environment_id: EnvironmentId,
    sequence: u64,
}

/// Remembers which notifications were delivered, so a restart does not repeat them.
pub(crate) async fn save_cursor(core: &Core, key: &ServerKey) {
    let Some(root) = &core.settings.cache_dir else {
        return;
    };
    let disk = core.cache.clone().lock_owned().await;
    let cursor = core.with(|state| {
        let server = state.servers.get(key)?;
        Some(CursorFile {
            environment_id: server.bound.clone()?,
            sequence: server.attention_cursor?,
        })
    });
    if let Some(cursor) = cursor {
        let path = server_dir(root, key).join("attention.json");
        writing(move || {
            let _guard = disk;
            replace(&path, &encode(&cursor)?, false)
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
    let starting = core.with(|state| {
        let server = state.servers.get(&key.server)?;
        server.tasks.is_empty().then(|| server.restored.clone())
    });
    if let Some(starting) = starting {
        starting.notified().await;
    }
    let info = core.with(|state| {
        let server = state.servers.get(&key.server)?;
        let environment = server.bound.clone()?;
        let entry = server.chats.get(&key.thread)?;
        let version = server
            .config
            .as_ref()
            .map(|config| config.environment.server_version.clone());
        entry
            .data
            .is_none()
            .then(|| (entry.changed.clone(), version, environment))
    });
    let Some((generation, version, environment)) = info else {
        return;
    };
    let path = chat_path(root, key);
    let permit = match core.cache_reads.clone().try_acquire_owned() {
        Ok(free) => free,
        Err(_) => {
            // Let a connected server supply the snapshot instead of waiting for other disks.
            let Some(mut sessions) =
                core.with(|state| Some(state.servers.get(&key.server)?.session.subscribe()))
            else {
                return;
            };
            tokio::select! {
                _ = sessions.wait_for(Option::is_some) => return,
                permit = core.cache_reads.clone().acquire_owned() => {
                    let Ok(permit) = permit else { return };
                    permit
                }
            }
        }
    };
    let thread = key.thread.clone();
    let Ok(Some(file)) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if std::fs::metadata(&path).ok()?.len() > budget::MAX_FILE {
            return None;
        }
        let text = std::fs::read_to_string(path).ok()?;
        let file: ChatFile = vanish_contracts::json::from_str(&text).ok()?;
        if file.environment_id.as_ref() != Some(&environment)
            || file.projection.thread.id.as_str() != &*thread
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
            config.environment.environment_id.clone(),
            config.environment.server_version.clone(),
            entry.data.as_ref()?.clone(),
            entry.sequence,
            entry.cursor.clone(),
            entry.has_more_history,
            entry.latest_local_turn_ordinal,
        ))
    });
    let Some((
        environment_id,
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
            environment_id: Some(environment_id),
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
        disk.configs.remove(key);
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
