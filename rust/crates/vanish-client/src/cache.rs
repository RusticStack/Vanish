//! What a screen shows before the connection is up: the list, the config and opened chats of the
//! last run. One folder per server.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::chat::ChatData;
use crate::chat_sync;
use crate::config::resume_identity;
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
struct ListFile {
    saved_at: i64,
    server_version: String,
    database_migration: Option<i64>,
    sequence: u64,
    threads: Vec<ThreadShell>,
    projects: Vec<ProjectShell>,
    #[serde(default)]
    later: Vec<Later>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChatFile {
    server_version: String,
    database_migration: Option<i64>,
    sequence: u64,
    projection: vanish_contracts::OrchestrationV2ThreadProjection,
    history_cursor: Option<String>,
    has_more_history: bool,
    latest_local_turn_ordinal: Option<u64>,
}

fn server_dir(root: &Path, key: &ServerKey) -> PathBuf {
    root.join(format!("s-{}", crate::http::encode(key.as_str())))
}

fn chat_path(root: &Path, key: &ChatKey) -> PathBuf {
    server_dir(root, &key.server).join(format!("t-{}.json", crate::http::encode(&key.thread)))
}

async fn read<T: serde::de::DeserializeOwned + Send + 'static>(path: PathBuf) -> Option<T> {
    // A missing or unreadable file only means there is nothing to show yet.
    tokio::task::spawn_blocking(move || {
        let text = std::fs::read_to_string(path).ok()?;
        vanish_contracts::json::from_str(&text).ok()
    })
    .await
    .ok()
    .flatten()
}

/// Writes beside the file and renames over it, so a crash leaves the old or the new one.
async fn write(path: PathBuf, bytes: Vec<u8>) {
    let written = tokio::task::spawn_blocking(move || {
        let Some(parent) = path.parent() else {
            return Ok(());
        };
        std::fs::create_dir_all(parent)?;
        let partial = path.with_extension("partial");
        std::fs::write(&partial, bytes)?;
        std::fs::rename(&partial, &path)
    })
    .await;
    // The cache only speeds up the next start; a failed write is reported, not acted on.
    if let Ok(Err(error)) = written {
        eprintln!("vanish-client: could not write the cache: {error}");
    }
}

pub(crate) async fn restore_server(core: &Rc<Core>, key: &ServerKey) {
    let Some(root) = core.settings.cache_dir.clone() else {
        return;
    };
    let dir = server_dir(&root, key);
    let config: Option<ServerConfig> = read(dir.join("config.json")).await;
    let list: Option<ListFile> = read(dir.join("shell.json")).await;
    let cursor: Option<CursorFile> = read(dir.join("attention.json")).await;
    core.with(|state| {
        let Some((server, changes)) = state.server(key) else {
            return;
        };
        // What was on screen or already notified needs no notification.
        server.attention_cursor = server
            .attention_cursor
            .max(cursor.map(|cursor| cursor.sequence))
            .max(list.as_ref().map(|list| list.sequence));
        if server.config.is_none()
            && let Some(config) = config
        {
            server.config = Some(Arc::new(config));
            changes.config = true;
        }
        if !server.shell.held
            && let Some(list) = list
        {
            let fresh = crate::time::now().epoch_millis() - list.saved_at < RESUME_WITHIN_MILLIS;
            server.shell.cached_identity = Some((list.server_version, list.database_migration));
            server
                .shell
                .load(list.sequence, list.threads, list.projects, changes);
            // Too old to resume: the rows stay on screen until the whole list arrives.
            server.shell.held = fresh;
            server.shell.current_at = list.saved_at;
            server.restore_later(list.later, changes);
        }
    });
}

pub(crate) async fn save_server(core: &Rc<Core>, key: &ServerKey) {
    let Some(root) = core.settings.cache_dir.clone() else {
        return;
    };
    let files = core.with(|state| {
        let server = state.servers.get(key)?;
        let config = server.config.as_deref()?;
        if !server.shell.held {
            return None;
        }
        let mut kept = config.clone();
        // What the machine reports right now would be stale when read back.
        kept.environment_themes = None;
        kept.usage_limit_sources = None;
        kept.host_pressure = None;
        let (server_version, database_migration) = resume_identity(config);
        let list = ListFile {
            saved_at: server.shell.current_at,
            server_version,
            database_migration,
            sequence: server.shell.view.sequence,
            threads: server
                .shell
                .base()
                .values()
                .map(|row| ThreadShell::clone(row))
                .collect(),
            projects: server
                .shell
                .view
                .projects
                .values()
                .map(|project| ProjectShell::clone(project))
                .collect(),
            later: server.later.clone(),
        };
        Some((
            serde_json::to_vec(&kept).ok()?,
            serde_json::to_vec(&list).ok()?,
        ))
    });
    if let Some((config, list)) = files {
        let dir = server_dir(&root, key);
        write(dir.join("config.json"), config).await;
        write(dir.join("shell.json"), list).await;
    }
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
    let Some(root) = core.settings.cache_dir.clone() else {
        return;
    };
    let cursor = core.with(|state| state.servers.get(key)?.attention_cursor);
    if let Some(sequence) = cursor
        && let Ok(bytes) = serde_json::to_vec(&CursorFile { sequence })
    {
        write(server_dir(&root, key).join("attention.json"), bytes).await;
    }
}

pub(crate) async fn restore_chat(core: &Rc<Core>, key: &ChatKey) {
    let Some(root) = core.settings.cache_dir.clone() else {
        return;
    };
    if core.with(|state| {
        state
            .chat(key)
            .is_none_or(|(entry, _)| entry.data.is_some())
    }) {
        return;
    }
    let Some(file) = read::<ChatFile>(chat_path(&root, key)).await else {
        return;
    };
    core.with(|state| {
        let identity = state
            .servers
            .get(&key.server)
            .and_then(|server| server.config.as_deref())
            .map(resume_identity);
        let Some((entry, changes)) = state.chat(key) else {
            return;
        };
        let mut data = ChatData::from_projection(file.projection);
        chat_sync::restored(&mut data);
        // A chat written by another server version is read again rather than resumed.
        if entry.data.is_some()
            || identity
                .is_some_and(|identity| identity != (file.server_version, file.database_migration))
        {
            return;
        }
        // Sequence 0 asks for the whole chat while this copy stays on screen.
        entry.sequence = if chat_sync::needs_snapshot(&data) {
            0
        } else {
            file.sequence
        };
        entry.cursor = file.history_cursor;
        entry.has_more_history = file.has_more_history;
        entry.latest_local_turn_ordinal = file.latest_local_turn_ordinal;
        entry.data = Some(Arc::new(data));
        entry.status = SyncStatus::Cached;
        *changes = crate::changes::ChatChanges::reset();
    });
}

pub(crate) async fn save_chat(core: &Rc<Core>, key: &ChatKey) {
    let Some(root) = core.settings.cache_dir.clone() else {
        return;
    };
    let file = core.with(|state| {
        let identity = state
            .servers
            .get(&key.server)?
            .config
            .as_deref()
            .map(resume_identity)?;
        let (entry, _) = state.chat(key)?;
        if !entry.unsaved || !entry.saveable() {
            return None;
        }
        entry.unsaved = false;
        let file = ChatFile {
            server_version: identity.0,
            database_migration: identity.1,
            sequence: entry.sequence,
            projection: entry.data.as_ref()?.to_projection(),
            history_cursor: entry.cursor.clone(),
            has_more_history: entry.has_more_history,
            latest_local_turn_ordinal: entry.latest_local_turn_ordinal,
        };
        serde_json::to_vec(&file).ok()
    });
    if let Some(bytes) = file {
        write(chat_path(&root, key), bytes).await;
    }
}

pub(crate) async fn remove_chat(core: &Rc<Core>, key: &ChatKey) {
    if let Some(root) = core.settings.cache_dir.clone() {
        let path = chat_path(&root, key);
        // Nothing to remove is the usual case.
        let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(path)).await;
    }
}

pub(crate) async fn remove_server(core: &Rc<Core>, key: &ServerKey) {
    if let Some(root) = core.settings.cache_dir.clone() {
        let path = server_dir(&root, key);
        let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(path)).await;
    }
}
