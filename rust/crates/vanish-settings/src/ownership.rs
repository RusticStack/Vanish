//! One server per data folder (`serverOwnership.ts`, `serverRuntimeState.ts`).
//!
//! The claim itself is `vanish_db::OwnerLock`, which the system releases when the process ends.
//! Beside it the owner publishes where it listens.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use vanish_contracts::DateTimeUtc;
pub use vanish_db::{LockError, OwnerLock};

use crate::files;

/// What `server-runtime.json` holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeState {
    pub version: u32,
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub port: u16,
    pub origin: String,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
}

impl RuntimeState {
    /// This process, listening on `host` (none or a wildcard means loopback) and `port`.
    #[must_use]
    pub fn current(host: Option<&str>, port: u16, server_version: Option<&str>) -> Self {
        let named = host.filter(|host| !host.is_empty());
        let address = match named {
            None | Some("0.0.0.0" | "::" | "[::]") => "127.0.0.1".to_owned(),
            Some(host) if host.contains(':') && !host.starts_with('[') => format!("[{host}]"),
            Some(host) => host.to_owned(),
        };
        Self {
            version: 1,
            pid: std::process::id(),
            owner_id: Some(uuid::Uuid::new_v4().to_string()),
            host: named.map(str::to_owned),
            port,
            origin: format!("http://{address}:{port}"),
            started_at: iso_now(),
            server_version: server_version.map(str::to_owned),
        }
    }
}

/// The current time as JavaScript writes it.
#[must_use]
pub fn iso_now() -> String {
    iso(epoch_millis(SystemTime::now()))
}

pub(crate) fn epoch_millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

pub(crate) fn iso(millis: i64) -> String {
    let time = DateTimeUtc::from_epoch_millis(millis).unwrap_or_default();
    match serde_json::to_value(time) {
        Ok(serde_json::Value::String(text)) => text,
        _ => String::new(),
    }
}

/// The published record of the running server; removed on drop unless another server's.
#[derive(Debug)]
pub struct Published {
    path: PathBuf,
    owner_id: Option<String>,
}

/// Writes the record. Only the holder of the folder's [`OwnerLock`] may call this.
///
/// # Errors
/// If it cannot be written.
pub fn publish(path: &Path, state: &RuntimeState) -> io::Result<Published> {
    let mut contents = serde_json::to_vec(state)?;
    contents.push(b'\n');
    files::write_atomic(path, &contents)?;
    Ok(Published {
        path: path.to_path_buf(),
        owner_id: state.owner_id.clone(),
    })
}

/// The record, or none when it is missing, empty or unreadable. The process that wrote it may be
/// gone: ask [`OwnerLock::is_held`] before trusting the origin.
#[must_use]
pub fn read(path: &Path) -> Option<RuntimeState> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                tracing::warn!(%error, "failed to read the server runtime state");
            }
            return None;
        }
    };
    if text.trim().is_empty() {
        return None;
    }
    serde_json::from_str::<RuntimeState>(text.trim())
        .inspect_err(|error| tracing::warn!(%error, "failed to read the server runtime state"))
        .ok()
        .filter(|state| state.version == 1)
}

impl Drop for Published {
    fn drop(&mut self) {
        if read(&self.path).is_some_and(|state| state.owner_id == self.owner_id)
            && let Err(error) = std::fs::remove_file(&self.path)
        {
            tracing::warn!(%error, "failed to remove the server runtime state");
        }
    }
}
