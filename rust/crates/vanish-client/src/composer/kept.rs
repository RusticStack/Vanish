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
use crate::{ChatKey, Client, CommandError, ServerKey};

/// Copies that belong to no message are removed after this long.
const KEEP_COPIES: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// What a composer holds beside its text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unsent {
    pub files: Vec<Prepared>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<PendingSend>,
    /// What the user chose for a chat that is not there yet. A chat keeps its own.
    pub selection: Option<Selection>,
    pub runtime_mode: Option<RuntimeMode>,
    pub interaction_mode: Option<ProviderInteractionMode>,
}

/// A durable send attempt. UI file handles expire on restart, so use Prepared::id here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingSend {
    pub id: String,
    pub text: String,
    pub contexts: serde_json::Value,
    pub files: Vec<String>,
    pub destinations: Vec<Destination>,
    /// Once the field is saved again, a later edit or discard must win on restart.
    pub restored: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Destination {
    pub thread: String,
    pub message: String,
    /// Only for a first message sent to several models.
    pub model: Option<Selection>,
}

impl PendingSend {
    /// A retry uses the original message and chat ids even after a partial multi-model send.
    pub fn plan(&mut self, previous: Option<&Self>, thread: &str, models: Vec<Selection>) {
        let retry = previous.filter(|last| {
            last.text == self.text && last.contexts == self.contexts && last.files == self.files
        });
        if let Some(last) = retry {
            self.id.clone_from(&last.id);
        } else if previous.is_some_and(|last| last.id == self.id) {
            // A stale caller may have reused the id of a message the server already accepted.
            self.id = crate::new_id().to_string();
        }
        let mut available = retry.map_or_else(Vec::new, |last| last.destinations.clone());
        let mut choose = |model: Option<Selection>| {
            if let Some(index) = available.iter().position(|old| old.model == model) {
                return available.remove(index);
            }
            if model.is_some() {
                Destination {
                    thread: crate::new_id().to_string(),
                    message: crate::new_id().to_string(),
                    model,
                }
            } else {
                Destination {
                    thread: thread.to_owned(),
                    message: self.id.clone(),
                    model,
                }
            }
        };
        self.destinations = if models.is_empty() {
            vec![choose(None)]
        } else {
            models.into_iter().map(Some).map(choose).collect()
        };
    }

    /// Only server projections count. An optimistic message and a missing page prove nothing.
    pub fn reconcile(&mut self, client: &Client, server: &ServerKey, new_chat: bool) {
        let list = new_chat.then(|| client.server(server)).flatten();
        self.destinations.retain(|destination| {
            let key = ChatKey::new(server.clone(), destination.thread.as_str());
            !list
                .as_ref()
                .is_some_and(|server| server.chats.threads.contains_key(&key.thread))
                && !client
                    .chat(&key)
                    .and_then(|chat| chat.data.clone())
                    .is_some_and(|data| data.messages.contains_key(destination.message.as_str()))
        });
    }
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

    fn example(id: &str) -> PendingSend {
        PendingSend {
            id: id.into(),
            text: "My draft".into(),
            contexts: serde_json::json!([{"id":"c1","kind":"mention","path":"src/main.rs"}]),
            files: vec!["a.txt".into()],
            destinations: Vec::new(),
            restored: false,
        }
    }

    #[test]
    fn only_a_retry_of_the_same_message_keeps_its_id_and_destination() {
        let mut original = example("first");
        original.plan(None, "original", vec![]);
        let mut retry = example("next");
        retry.plan(Some(&original), "another", vec![]);
        assert_eq!(retry, original);
        let mut changed = example("new");
        changed.contexts[0]["path"] = serde_json::json!("another.rs");
        changed.plan(Some(&original), "another", vec![]);
        assert_eq!(changed.destinations[0].message, "new");
        let mut changed = example("other-file");
        changed.files = vec!["b.txt".into()];
        changed.plan(Some(&original), "another", vec![]);
        assert_eq!(changed.destinations[0].message, "other-file");

        let mut replacement = original.clone();
        replacement.files = vec!["another-prepared-id".into()];
        replacement.plan(Some(&original), "original", vec![]);
        assert_ne!(replacement.id, original.id);
        assert_eq!(replacement.destinations[0].message, replacement.id);
        let mut retry = replacement.clone();
        retry.plan(Some(&replacement), "original", vec![]);
        assert_eq!(retry, replacement);
    }

    #[test]
    fn each_model_keeps_its_own_chat_and_message_after_a_partial_send_and_restart() {
        let model = |name: &str| Selection {
            instance: "codex".to_owned(),
            model: name.to_owned(),
            options: Vec::new(),
        };
        let mut original = example("first");
        original.plan(None, "project", vec![model("a"), model("b"), model("c")]);
        assert_ne!(
            original.destinations[0].thread,
            original.destinations[1].thread
        );
        assert_ne!(
            original.destinations[0].message,
            original.destinations[1].message
        );
        original.destinations.remove(1);
        let bytes = serde_json::to_vec(&original).unwrap();
        let previous = serde_json::from_slice(&bytes).unwrap();
        let mut retry = example("retry");
        retry.plan(Some(&previous), "another", vec![model("c"), model("a")]);
        original.destinations.reverse();
        assert_eq!(retry, original);
    }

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
            pending: files.iter().any(|file| file.id == "a.txt").then(|| {
                let mut pending = example("original");
                pending.plan(None, "chat", vec![]);
                pending
            }),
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
