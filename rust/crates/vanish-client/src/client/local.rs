//! Replacing the server data on this computer is different from changing its address.
//! Each local server keeps its own key, including for drafts and work outside this crate.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Client, CommandError, Pending, Phase, ServerKey, ServerTarget, cache};

const FILE: &str = "local-server.json";

#[derive(Serialize, Deserialize)]
struct Selection {
    selected: String,
    keys: BTreeMap<String, String>,
}

fn read(dir: &Path) -> io::Result<Option<Selection>> {
    let text = match std::fs::read_to_string(dir.join(FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let choice: Selection = vanish_contracts::json::from_str(&text).map_err(io::Error::other)?;
    let mut keys = BTreeSet::new();
    let valid = choice.keys.values().all(|key| {
        keys.insert(key)
            && (key == "local"
                || key.strip_prefix("local-").is_some_and(|id| {
                    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
    });
    if !valid || !choice.keys.contains_key(&choice.selected) {
        return Err(io::Error::other("The saved local server is unknown."));
    }
    Ok(Some(choice))
}

fn select(dir: &Path, key: &ServerKey, expected: Option<String>, actual: String) -> io::Result<()> {
    let mut keys = match read(dir)? {
        Some(choice) if choice.selected == actual => return Ok(()),
        Some(choice) if choice.keys[&choice.selected] == key.as_str() => choice.keys,
        None if key.as_str() == "local" => BTreeMap::new(),
        _ => return Err(io::Error::other("The selection changed. Restart Vanish.")),
    };
    if let Some(expected) = expected {
        keys.insert(expected, key.to_string());
    }
    keys.entry(actual.clone())
        .or_insert_with(|| format!("local-{}", crate::new_id()));
    let choice = Selection {
        selected: actual,
        keys,
    };
    cache::replace(&dir.join(FILE), &serde_json::to_vec(&choice)?, true)
}

impl Client {
    /// Read once when starting the desktop client. An installation that never switched
    /// servers keeps the original key, even before its first confirmed connection.
    pub fn local_server(state_dir: Option<&Path>) -> io::Result<ServerTarget> {
        let choice = state_dir.map(read).transpose()?.flatten();
        let (key, id) = match choice {
            Some(choice) => (
                ServerKey::new(&choice.keys[&choice.selected]),
                Some(choice.selected),
            ),
            None => (ServerKey::new("local"), None),
        };
        let mut target = ServerTarget::new(key, "This computer", "");
        target.this_machine = true;
        target.environment_id = id;
        Ok(target)
    }

    /// Select only the server the user saw in the warning. Keep the current process on
    /// its existing key so an open editor or a queued request cannot change destination.
    pub fn select_local_server(&self, actual: String) -> Pending<()> {
        self.answer(move |core| async move {
            let dir = core.settings.state_dir.clone().ok_or_else(|| {
                CommandError::Unreadable("There is no folder to save the selection.".to_owned())
            })?;
            let guard = core.pending_writer.clone().lock_owned().await;
            let (key, expected) = core
                .with(|state| {
                    let server = state
                        .servers
                        .values()
                        .find(|server| server.target.this_machine)?;
                    let status = &server.connection;
                    let replacement = status.failure.as_ref()?.replacement.as_ref()?;
                    (status.phase == Phase::Error && *replacement == actual).then(|| {
                        (
                            server.target.key.clone(),
                            server
                                .target
                                .environment_id
                                .clone()
                                .or_else(|| server.environment_id()),
                        )
                    })
                })
                .ok_or_else(|| {
                    CommandError::Unreadable(
                        "The local server changed. Check its identity again.".to_owned(),
                    )
                })?;
            tokio::task::spawn_blocking(move || {
                let _guard = guard;
                select(&dir, &key, expected, actual)
            })
            .await
            .map_err(|error| CommandError::Unreadable(error.to_string()))?
            .map_err(|error| CommandError::Unreadable(error.to_string()))
        })
    }
}
