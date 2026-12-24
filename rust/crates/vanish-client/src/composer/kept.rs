//! What belongs to messages that were not sent yet: it is back after a restart.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use vanish_contracts::{ProviderInteractionMode, RuntimeMode};

use super::files::{Prepared, blocking, write_file};
use super::models::Selection;
use super::wire::{Reply, run};
use crate::{Client, CommandError};

/// Copies that belong to no message are removed after this long.
const KEEP_COPIES: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// What a composer holds beside its text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unsent {
    pub files: Vec<Prepared>,
    /// What the user chose for a chat that is not there yet. A chat keeps its own.
    pub selection: Option<Selection>,
    pub runtime_mode: Option<RuntimeMode>,
    pub interaction_mode: Option<ProviderInteractionMode>,
}

/// By the name of the composer.
pub type Kept = BTreeMap<String, Unsent>;

/// The number of the newest list on disk. Writes run beside each other and may arrive late.
static WRITTEN: Mutex<u64> = Mutex::new(0);

fn index(folder: &Path) -> PathBuf {
    folder.join("unsent.json")
}

fn told(message: &str) -> CommandError {
    CommandError::Refused {
        tag: None,
        message: message.to_owned(),
    }
}

fn load(folder: &Path) -> Result<Kept, CommandError> {
    let failed = || told("The files of the drafts could not be read.");
    let mut kept: Kept = match fs::read(index(folder)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| failed())?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Kept::new(),
        Err(_) => return Err(failed()),
    };
    for unsent in kept.values_mut() {
        unsent.files.retain(|file| file.path.is_file());
    }
    kept.retain(|_, unsent| *unsent != Unsent::default());
    Ok(kept)
}

/// Removes copies that an earlier run left behind.
fn clean(copies: &Path, kept: &Kept) {
    let files = kept.values().flat_map(|unsent| &unsent.files);
    let used: HashSet<&Path> = files.map(|file| &*file.path).collect();
    for entry in fs::read_dir(copies).into_iter().flatten().flatten() {
        let path = entry.path();
        let old = entry
            .metadata()
            .and_then(|about| about.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok())
            .is_some_and(|age| age > KEEP_COPIES);
        if old && !used.contains(&*path) {
            let _ = fs::remove_file(path);
        }
    }
}

fn save(folder: &Path, number: u64, kept: &Kept) -> Result<(), CommandError> {
    let mut written = WRITTEN.lock().unwrap_or_else(PoisonError::into_inner);
    if *written >= number {
        return Ok(());
    }
    let failed = || told("The files of the draft could not be saved.");
    let bytes = serde_json::to_vec(kept).map_err(|_| failed())?;
    write_file(&index(folder), &bytes).map_err(|_| failed())?;
    *written = number;
    Ok(())
}

/// What an earlier run kept in `folder`, without files that are gone. Removes the `copies`
/// that belong to nothing any more.
pub fn read_kept(client: &Client, folder: PathBuf, copies: PathBuf) -> Reply<Kept> {
    run(client, move |_| {
        blocking(move || {
            let kept = load(&folder)?;
            clean(&copies, &kept);
            Ok(kept)
        })
    })
}

/// Writes the list down. The newest call wins.
pub fn write_kept(client: &Client, folder: PathBuf, kept: Kept) -> Reply<()> {
    // Of the whole program: Android can start the app again within it.
    static ASKED: AtomicU64 = AtomicU64::new(0);
    let number = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
    run(client, move |_| {
        blocking(move || save(&folder, number, &kept))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composer::files::FileKind;

    #[test]
    fn what_was_not_sent_is_back_after_a_restart_and_a_late_write_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = folder.path().join(name);
            fs::write(&path, "content").unwrap();
            Prepared {
                id: name.to_owned(),
                name: name.to_owned(),
                kind: FileKind::File,
                mime: "text/plain".to_owned(),
                path,
                owned: true,
                size: 7,
                digest: None,
                window: None,
            }
        };
        assert_eq!(load(folder.path()).unwrap(), Kept::new());
        let (stays, goes) = (file("a.txt"), file("b.txt"));
        let chosen = Unsent {
            selection: Some(Selection {
                instance: "codex".to_owned(),
                model: "gpt-5.5".to_owned(),
                options: Vec::new(),
            }),
            runtime_mode: Some(RuntimeMode::FullAccess),
            ..Unsent::default()
        };
        let files = |files: Vec<Prepared>| Unsent {
            files,
            ..Unsent::default()
        };
        let kept = Kept::from([
            ("chat".to_owned(), files(vec![stays.clone(), goes.clone()])),
            ("new".to_owned(), chosen.clone()),
            ("lost".to_owned(), files(vec![goes.clone()])),
        ]);
        save(folder.path(), 2, &kept).unwrap();
        save(folder.path(), 1, &Kept::new()).unwrap();
        fs::remove_file(goes.path).unwrap();
        let back = Kept::from([
            ("chat".to_owned(), files(vec![stays])),
            ("new".to_owned(), chosen),
        ]);
        assert_eq!(load(folder.path()).unwrap(), back);
    }
}
