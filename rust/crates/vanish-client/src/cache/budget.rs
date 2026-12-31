//! Only rebuildable chat snapshots participate. Drafts, offline commands and server metadata
//! have their own storage and never enter this inventory.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use crate::ChatKey;
use crate::core::Core;

pub(super) const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_DISK: u64 = 192 * 1024 * 1024;
const MAX_FILES: usize = 128;
const MAX_CLOSED: usize = 12;
const CLOSED_BYTES: usize = 48 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Files {
    /// Oldest first. Filled on the first write, off the client thread.
    entries: Option<VecDeque<(PathBuf, u64)>>,
}

impl Files {
    fn scan(root: &Path) -> VecDeque<(PathBuf, u64)> {
        let mut files = Vec::new();
        for dir in fs::read_dir(root).into_iter().flatten().flatten() {
            if !dir.file_name().to_string_lossy().starts_with("s-")
                || !dir.file_type().is_ok_and(|kind| kind.is_dir())
            {
                continue;
            }
            for file in fs::read_dir(dir.path()).into_iter().flatten().flatten() {
                let name = file.file_name();
                let name = name.to_string_lossy();
                if name == super::DISPLAY_PARTIAL
                    && file.file_type().is_ok_and(|kind| kind.is_file())
                    && let Ok(lock) = super::display_lock(&dir.path())
                    && lock.try_lock().is_ok()
                {
                    let _ = fs::remove_file(file.path());
                }
                if !name.starts_with("t-") || !name.ends_with(".json") {
                    continue;
                }
                if let Ok(meta) = file.metadata()
                    && meta.is_file()
                    && let Ok(modified) = meta.modified()
                {
                    files.push((modified, file.path(), meta.len()));
                }
            }
        }
        files.sort_unstable_by_key(|file| file.0);
        files
            .into_iter()
            .map(|(_, path, size)| (path, size))
            .collect()
    }

    pub(super) fn wrote(&mut self, root: &Path, path: PathBuf, size: u64) {
        let entries = self.entries.get_or_insert_with(|| Self::scan(root));
        entries.retain(|(old, _)| old != &path);
        entries.push_back((path, size));
        let mut total: u64 = entries.iter().map(|entry| entry.1).sum();
        while entries.len() > MAX_FILES || total > MAX_DISK {
            let Some((old, size)) = entries.pop_front() else {
                break;
            };
            total = total.saturating_sub(size);
            if let Err(error) = fs::remove_file(old)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("vanish-client: could not retire a cached chat: {error}");
                self.entries = None;
                return;
            }
        }
    }

    pub(super) fn forget(&mut self, path: &Path) {
        if let Some(entries) = &mut self.entries {
            entries.retain(|(old, _)| !old.starts_with(path));
        }
    }
}

pub(crate) fn under_pressure(server: &crate::core::Server) -> bool {
    use vanish_contracts::HostPressureLevel;
    server.target.this_machine
        && server.config.as_ref().is_some_and(|config| {
            config.settings.protect_this_pc
                && config.host_pressure.as_ref().is_some_and(|pressure| {
                    matches!(
                        pressure.memory,
                        HostPressureLevel::Elevated | HostPressureLevel::Severe
                    )
                })
        })
}

/// The budget spans all servers. Use the actual encoded size where available. Expanded histories
/// can grow without a bound. Keep a few recent chats even before an encoded size is available.
pub(crate) fn trim(core: &Core, pressure: bool) {
    core.with(|state| {
        let pressure = pressure || state.servers.values().any(under_pressure);
        let mut closed = Vec::new();
        for (key, server) in &state.servers {
            for (id, entry) in &server.chats {
                if entry.readers != 0
                    || server.pending.contains_key(id)
                    || server.launching.contains(id)
                {
                    continue;
                }
                let Some(at) = entry.closed_at else { continue };
                let bytes = if entry.expanded {
                    CLOSED_BYTES + 1
                } else if entry.cached_bytes == 0 {
                    8 * 1024 * 1024
                } else {
                    entry.cached_bytes
                };
                closed.push((
                    at,
                    ChatKey {
                        server: key.clone(),
                        thread: id.clone(),
                    },
                    bytes,
                ));
            }
        }
        closed.sort_unstable_by_key(|(at, _, _)| std::cmp::Reverse(*at));
        let mut held = 0;
        let mut count = 0;
        for (closed_at, key, bytes) in closed {
            if !pressure
                && closed_at.elapsed() < crate::chat_sync::RELEASE_AFTER
                && count < MAX_CLOSED
                && bytes <= CLOSED_BYTES - held
            {
                held += bytes;
                count += 1;
            } else if let Some(server) = state.servers.get_mut(&key.server) {
                server.chats.remove(&key.thread);
                state.changes.chat(&key).reset = true;
            }
        }
    });
}
