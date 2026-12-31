//! What belongs to messages that were not sent yet: it is back after a restart.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use vanish_contracts::{ProviderInteractionMode, RuntimeMode, ThreadGroup};

use super::files::{
    FileKind, MAX_ATTACHMENTS, MAX_PICTURES, Prepared, SavedInput, blocking, write_file,
};
use super::models::Selection;
use super::wire::{Reply, run};
use crate::{ChatKey, Client, CommandError, Delivery, ServerKey, Workspace};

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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preparing: Vec<SavedInput>,
    pub destinations: Vec<Destination>,
    /// Earlier versions recorded only the body and destinations. They can still be retried by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<SendIntent>,
    /// Once the field is saved again, a later edit or discard must win on restart.
    pub restored: bool,
}

/// What was confirmed at Send, independent of later changes to the chat on another device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SendIntent {
    pub server: String,
    pub thread: Option<String>,
    pub project: Option<String>,
    pub selection: Option<Selection>,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    pub delivery: Delivery,
    pub fresh_context: bool,
    pub compact_first: bool,
    pub workspace: Workspace,
    pub group: Option<ThreadGroup>,
    pub timing: SendTiming,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SendTiming {
    Now,
    /// Before loading the chat, the displayed modes are only guesses.
    Waiting {
        modes_known: bool,
    },
    OnReconnect,
}

impl SendIntent {
    fn same_target(&self, other: &Self) -> bool {
        self.server == other.server && self.thread == other.thread && self.project == other.project
    }

    fn same_choices(&self, other: &Self) -> bool {
        self.same_target(other)
            && self.selection == other.selection
            && self.runtime_mode == other.runtime_mode
            && self.interaction_mode == other.interaction_mode
            && self.fresh_context == other.fresh_context
            && self.workspace == other.workspace
            && self.group == other.group
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Destination {
    pub thread: String,
    pub message: String,
    /// Only for a first message sent to several models.
    pub model: Option<Selection>,
}

impl PendingSend {
    fn same_body(&self, previous: &Self) -> bool {
        self.text == previous.text
            && self.contexts == previous.contexts
            && self.files == previous.files
    }

    /// An offline queue entry is a reference to a confirmed attempt. Never silently replace it.
    pub fn resume(
        &mut self,
        previous: &Self,
        id: &str,
        models: &[Selection],
    ) -> Result<(), &'static str> {
        const CHANGED: &str = "Check the changed draft before sending it again";
        let current = self.intent.as_ref().ok_or(CHANGED)?;
        let mut confirmed = previous.intent.clone().ok_or(CHANGED)?;
        if previous.id != id
            || !self.same_body(previous)
            || !current.same_target(&confirmed)
            || current.workspace != confirmed.workspace
            || previous.destinations.is_empty()
            || !previous
                .destinations
                .iter()
                .filter_map(|to| to.model.as_ref())
                .eq(models)
        {
            return Err(CHANGED);
        }
        if matches!(confirmed.timing, SendTiming::Waiting { modes_known: false }) {
            confirmed.runtime_mode = current.runtime_mode;
            confirmed.interaction_mode = current.interaction_mode;
            confirmed.selection = current.selection.clone();
            confirmed.timing = SendTiming::Now;
        } else {
            confirmed.timing = SendTiming::OnReconnect;
        }
        self.id.clone_from(&previous.id);
        self.destinations.clone_from(&previous.destinations);
        self.intent = Some(confirmed);
        Ok(())
    }

    /// A retry uses the original message and chat ids even after a partial multi-model send.
    pub fn plan(&mut self, previous: Option<&Self>, thread: &str, models: Vec<Selection>) {
        let retry = previous.filter(|last| {
            self.same_body(last)
                && last.intent.as_ref().is_none_or(|old| {
                    self.intent
                        .as_ref()
                        .is_some_and(|intent| intent.same_choices(old))
                })
        });
        if let Some(last) = retry {
            self.id.clone_from(&last.id);
            // Acceptance itself may have started a turn or changed the compaction offer.
            if let (Some(intent), Some(old)) = (&mut self.intent, &last.intent) {
                intent.delivery = old.delivery;
                intent.compact_first = old.compact_first;
            }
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

pub(super) fn load(folder: &Path) -> Result<Kept, CommandError> {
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
    let inputs = kept
        .values()
        .filter_map(|draft| draft.pending.as_ref())
        .flat_map(|pending| pending.preparing.iter().map(|input| input.path.as_path()));
    let used: HashSet<&Path> = files.map(|file| &*file.path).chain(inputs).collect();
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

fn finish_inputs(copies: &Path, draft: &mut Unsent) -> bool {
    let Some(pending) = &mut draft.pending else {
        return false;
    };
    let before = pending.preparing.len();
    let files = &mut draft.files;
    pending.preparing.retain(|input| {
        if files.iter().any(|file| file.id == input.id) {
            return false;
        }
        let Some(at) = pending.files.iter().position(|id| *id == input.id) else {
            return false;
        };
        let Some(file) = input.finish(copies) else {
            return true;
        };
        let pictures = files
            .iter()
            .chain([&file])
            .filter(|file| file.kind == FileKind::Image)
            .map(|file| file.size)
            .sum::<u64>();
        if files.len() >= MAX_ATTACHMENTS
            || pictures > MAX_PICTURES
            || files.iter().any(|old| old.same_as(&file))
        {
            return true;
        }
        files.insert(at.min(files.len()), file);
        false
    });
    pending.preparing.len() != before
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
/// that belong to nothing any more. Completed inputs need a journal acknowledgement.
pub fn read_kept(client: &Client, folder: PathBuf, copies: PathBuf) -> Reply<(Kept, bool)> {
    run(client, move |_| {
        blocking(move || {
            let mut kept = load(&folder)?;
            clean(&copies, &kept);
            let mut changed = false;
            for draft in kept.values_mut() {
                changed |= finish_inputs(&copies, draft);
            }
            Ok((kept, changed))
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

    fn example(id: &str) -> PendingSend {
        PendingSend {
            id: id.into(),
            text: "My draft".into(),
            contexts: serde_json::json!([{"id":"c1","kind":"mention","path":"src/main.rs"}]),
            files: vec!["a.txt".into()],
            preparing: Vec::new(),
            destinations: Vec::new(),
            intent: None,
            restored: false,
        }
    }

    fn confirmed(id: &str) -> PendingSend {
        let mut message = example(id);
        message.intent = Some(SendIntent {
            server: "local".into(),
            thread: Some("chat".into()),
            project: None,
            selection: Some(Selection {
                instance: "codex".into(),
                model: "chosen".into(),
                options: vec![],
            }),
            runtime_mode: RuntimeMode::ApprovalRequired,
            interaction_mode: ProviderInteractionMode::Plan,
            delivery: Delivery::Queue,
            fresh_context: true,
            compact_first: false,
            workspace: Workspace::Root { branch: None },
            group: None,
            timing: SendTiming::Now,
        });
        message
    }

    #[test]
    fn offline_replay_keeps_the_confirmed_attempt_and_refuses_a_replacement() {
        let mut original = confirmed("original");
        original.intent.as_mut().unwrap().timing = SendTiming::Waiting { modes_known: true };
        original.plan(None, "chat", vec![]);
        let previous = serde_json::from_slice(&serde_json::to_vec(&original).unwrap()).unwrap();
        let mut replay = confirmed("after restart");
        let current = replay.intent.as_mut().unwrap();
        current.runtime_mode = RuntimeMode::FullAccess;
        current.interaction_mode = ProviderInteractionMode::Default;
        current.selection = None;
        current.fresh_context = false;
        current.delivery = Delivery::Steer;
        replay.resume(&previous, "original", &[]).unwrap();
        original.intent.as_mut().unwrap().timing = SendTiming::OnReconnect;
        assert_eq!(replay, original);

        assert!(replay.resume(&previous, "discarded", &[]).is_err());
        replay.files[0] = "replacement".into();
        assert!(replay.resume(&previous, "original", &[]).is_err());
        replay.files = original.files.clone();
        replay.intent.as_mut().unwrap().thread = Some("another".into());
        assert!(replay.resume(&previous, "original", &[]).is_err());
    }

    #[test]
    fn a_chat_that_had_not_loaded_uses_its_actual_modes_on_reconnect() {
        let mut queued = confirmed("offline");
        queued.intent.as_mut().unwrap().timing = SendTiming::Waiting { modes_known: false };
        queued.plan(None, "chat", vec![]);
        let mut replay = confirmed("new");
        replay.intent.as_mut().unwrap().interaction_mode = ProviderInteractionMode::Default;
        replay.intent.as_mut().unwrap().selection = None;
        replay.resume(&queued, "offline", &[]).unwrap();
        let intent = replay.intent.unwrap();
        assert_eq!(intent.timing, SendTiming::Now);
        assert_eq!(intent.interaction_mode, ProviderInteractionMode::Default);
        assert_eq!(intent.selection, None);
        assert!(intent.fresh_context);
        assert_eq!(replay.destinations, queued.destinations);
    }

    #[test]
    fn a_discard_retires_the_attempt_and_undo_returns_it() {
        let mut original = confirmed("lost receipt");
        original.plan(None, "chat", vec![]);
        let mut draft = Unsent {
            pending: Some(original.clone()),
            ..Default::default()
        };
        let discarded = draft.pending.take();
        let mut replacement = confirmed("new");
        replacement.plan(draft.pending.as_ref(), "chat", vec![]);
        assert_ne!(replacement.destinations, original.destinations);
        draft.pending = discarded;
        let mut retry = confirmed("retry");
        retry.intent.as_mut().unwrap().delivery = Delivery::Steer;
        retry.intent.as_mut().unwrap().compact_first = true;
        retry.plan(draft.pending.as_ref(), "chat", vec![]);
        assert_eq!(retry, original);
        let mut changed = confirmed("changed");
        changed.intent.as_mut().unwrap().fresh_context = false;
        changed.plan(draft.pending.as_ref(), "chat", vec![]);
        assert_ne!(changed.destinations, original.destinations);
    }

    #[test]
    fn an_older_record_needs_review_before_retry() {
        let mut old = example("older");
        old.plan(None, "chat", vec![]);
        let bytes = serde_json::to_vec(&old).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("intent"));
        let previous = serde_json::from_slice(&bytes).unwrap();
        let mut retry = confirmed("new");
        assert!(retry.resume(&previous, "older", &[]).is_err());
        retry.plan(Some(&previous), "chat", vec![]);
        assert_eq!(retry.destinations, old.destinations);
    }

    #[test]
    fn a_restart_finishes_pending_paste_and_pick_in_the_confirmed_order() {
        use super::super::files::{NewFile, Preparing, ServerPlace};
        let dir = tempfile::tempdir().unwrap();
        let copies = dir.path().join("files");
        let path = dir.path().join("my notes.txt");
        fs::write(&path, "from disk").unwrap();
        let input = |id: &str, file: NewFile| {
            Preparing {
                id: id.into(),
                source: std::sync::Arc::new(file),
                place: ServerPlace::Elsewhere,
                resize: false,
            }
            .save(&copies)
            .unwrap()
        };
        let pasted = NewFile::Bytes {
            name: "paste.txt".into(),
            bytes: b"my paste".to_vec(),
            window: None,
        };
        let mut original = confirmed("original");
        original.intent.as_mut().unwrap().timing = SendTiming::Waiting { modes_known: true };
        original.files = vec!["paste".into(), "pick".into()];
        original.preparing = vec![input("paste", pasted), input("pick", NewFile::Path(path))];
        original.plan(None, "chat", vec![]);
        let saved = Unsent {
            pending: Some(original.clone()),
            ..Default::default()
        };
        fs::write(
            index(dir.path()),
            serde_json::to_vec(&serde_json::json!({"chat": saved})).unwrap(),
        )
        .unwrap();

        let mut draft = load(dir.path()).unwrap().remove("chat").unwrap();
        assert!(finish_inputs(&copies, &mut draft));
        assert_eq!(draft.files.len(), 2);
        assert_eq!(fs::read(&draft.files[0].path).unwrap(), b"my paste");
        assert_eq!(fs::read(&draft.files[1].path).unwrap(), b"from disk");
        let mut retry = confirmed("another");
        retry.files = draft.files.iter().map(|file| file.id.clone()).collect();
        retry
            .resume(draft.pending.as_ref().unwrap(), "original", &[])
            .unwrap();
        assert_eq!(retry.destinations, original.destinations);
        assert!(retry.intent.unwrap().fresh_context);
        draft.pending = Some(original);
        assert!(finish_inputs(&copies, &mut draft));
        assert!(!finish_inputs(&copies, &mut draft));
        assert_eq!(draft.files.len(), 2);
        assert!(draft.pending.unwrap().preparing.is_empty());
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
