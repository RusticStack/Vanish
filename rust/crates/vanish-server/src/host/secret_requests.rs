//! Secrets a person gives an agent. An answer stays in the secret store behind a reference that
//! works once; the chat records only that it was answered. A `file` request, and a secret pasted
//! into the chat, moves its value to a file only the owner can read, for the agent's own shell.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit as _, Mac as _};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::sync::Mutex;
use vanish_contracts::{
    CommandId, OrchestrationV2RunStatus as RunStatus, OrchestrationV2SecretRequestStatus as Status,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemSecretRequest, ProjectId,
    SecretRequestAnswerInput, SecretRequestAnswerInputAnswer as Answer, SecretRequestError,
    SecretRequestFailureReason as Reason, ThreadId, TurnItemId,
};
use vanish_core::dispatch::CommandSink;
use vanish_core::model::ServerCommand;
use vanish_core::store::reads;
use vanish_http::secrets::{SecretError, SecretStore};

use super::records::Records;
use crate::rpc::blocking;

const PREFIX: &str = "secret-ref:";
const STORE_PREFIX: &str = "secret-request-";
const TTL: Duration = Duration::from_secs(24 * 60 * 60);
const SWEEP_EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    project_id: String,
    value: String,
    saved_at: f64,
}

/// Where a `file` request's values went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Saved {
    File(String),
    Files(IndexMap<String, String>),
}

type Item = Box<OrchestrationV2TurnItemSecretRequest>;

pub(crate) struct SecretRequests {
    disk: Arc<OnDisk>,
    records: Records,
    commands: Arc<dyn CommandSink>,
    /// One answer at a time: fields are stored one by one, so two racing answers could each keep
    /// some of their values on one card.
    answering: Mutex<()>,
    /// Nobody reads a reference that is being used up.
    consuming: Mutex<()>,
}

fn failed(reason: Reason) -> SecretRequestError {
    SecretRequestError {
        tag: Default::default(),
        reason,
        provider: None,
        cause: None,
    }
}

fn millis() -> f64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    since.as_millis() as f64
}

fn expired(saved_at: f64) -> bool {
    millis() - saved_at > TTL.as_millis() as f64
}

/// `None` names the value of a request without fields.
fn field_names(item: &OrchestrationV2TurnItemSecretRequest) -> Vec<Option<String>> {
    match &item.fields {
        Some(fields) => fields.iter().map(|f| Some(f.name.clone())).collect(),
        None => vec![None],
    }
}

/// The value of each answered field, unless the answer misses a required field, names an unknown
/// one, or is empty.
fn answer_values(
    item: &OrchestrationV2TurnItemSecretRequest,
    answer: &Answer,
) -> Option<Vec<(Option<String>, String)>> {
    match (answer, &item.fields) {
        (Answer::Save(save), None) => Some(vec![(None, save.secret.clone())]),
        (Answer::Save2(save), Some(fields)) => {
            let mut values = Vec::new();
            for field in fields {
                match save.values.get(&field.name) {
                    Some(value) => values.push((Some(field.name.clone()), value.clone())),
                    None if field.optional.is_some() => {}
                    None => return None,
                }
            }
            (!values.is_empty() && values.len() == save.values.len()).then_some(values)
        }
        _ => None,
    }
}

fn ended(status: RunStatus) -> bool {
    matches!(
        status,
        RunStatus::Completed
            | RunStatus::Failed
            | RunStatus::Cancelled
            | RunStatus::Interrupted
            | RunStatus::RolledBack
    )
}

struct OnDisk {
    store: SecretStore,
    folder: PathBuf,
    key: String,
}

impl OnDisk {
    fn reference(&self, thread: &ThreadId, item: &str, field: Option<&str>) -> String {
        let mut text = format!("{thread}\0{item}");
        if let Some(field) = field {
            text.push('\0');
            text.push_str(field);
        }
        // Any key length fits an HMAC.
        let tag = Hmac::<Sha256>::new_from_slice(self.key.as_bytes())
            .map(|mut mac| {
                mac.update(text.as_bytes());
                mac.finalize().into_bytes().to_vec()
            })
            .unwrap_or_default();
        format!("{PREFIX}{}", hex(tag.get(..16).unwrap_or_default()))
    }

    fn name(reference: &str) -> String {
        format!("{STORE_PREFIX}{}", hash(reference))
    }

    fn file(&self, reference: &str) -> PathBuf {
        self.folder.join("files").join(hash(reference))
    }

    fn store(
        &self,
        thread: &ThreadId,
        item: &str,
        project: &ProjectId,
        values: &[(Option<String>, String)],
        omitted: &[Option<String>],
    ) -> Result<(), SecretError> {
        for (field, value) in values {
            let stored = Stored {
                project_id: project.to_string(),
                value: value.clone(),
                saved_at: millis(),
            };
            let bytes = serde_json::to_vec(&stored).unwrap_or_default();
            let reference = self.reference(thread, item, field.as_deref());
            self.store.set(&Self::name(&reference), &bytes)?;
        }
        self.remove(thread, item, omitted)
    }

    fn remove(
        &self,
        thread: &ThreadId,
        item: &str,
        fields: &[Option<String>],
    ) -> Result<(), SecretError> {
        for field in fields {
            let reference = self.reference(thread, item, field.as_deref());
            self.store.remove(&Self::name(&reference))?;
        }
        Ok(())
    }

    fn read(&self, reference: &str, project: &str) -> Result<String, Reason> {
        if !valid(reference) {
            return Err(Reason::InvalidRef);
        }
        let name = Self::name(reference);
        let bytes = self.store.get(&name).map_err(|_| Reason::ReadFailed)?;
        let stored = bytes
            .and_then(|bytes| serde_json::from_slice::<Stored>(&bytes).ok())
            .filter(|stored| stored.project_id == project)
            .ok_or(Reason::RefUnavailable)?;
        if expired(stored.saved_at) {
            self.forget(&name);
            return Err(Reason::RefExpired);
        }
        Ok(stored.value)
    }

    fn forget(&self, name: &str) -> bool {
        self.store
            .remove(name)
            .inspect_err(|error| tracing::warn!(%error, "could not delete a secret request value"))
            .is_ok()
    }

    /// One use: the value moves into whatever used it. If it cannot be deleted it is not handed
    /// out.
    fn consume(&self, reference: &str, project: &str) -> Result<String, Reason> {
        let value = self.read(reference, project)?;
        if self.forget(&Self::name(reference)) {
            Ok(value)
        } else {
            Err(Reason::ConsumeFailed)
        }
    }

    /// The stored value goes only once the file is complete, so a failed write can be tried
    /// again, and a second call gets the file of the first.
    fn deliver(&self, reference: &str, project: &str) -> Result<String, Reason> {
        let file = self.file(reference);
        if !file.exists() {
            let value = self.read(reference, project)?;
            write_owned(&file, &value).map_err(|_| Reason::StoreFailed)?;
        }
        if self.forget(&Self::name(reference)) {
            Ok(file.to_string_lossy().into_owned())
        } else {
            Err(Reason::ConsumeFailed)
        }
    }

    /// Removes what nobody picked up within a day.
    fn sweep(&self) -> io::Result<()> {
        for entry in fs::read_dir(&self.folder)?.flatten() {
            let file = entry.file_name();
            let Some(name) = file.to_str().and_then(|name| name.strip_suffix(".bin")) else {
                continue;
            };
            if !name.strip_prefix(STORE_PREFIX).is_some_and(is_hash) {
                continue;
            }
            let live = self
                .store
                .get(name)
                .ok()
                .flatten()
                .and_then(|bytes| serde_json::from_slice::<Stored>(&bytes).ok())
                .is_some_and(|stored| !expired(stored.saved_at));
            if !live {
                self.forget(name);
            }
        }
        let files = match fs::read_dir(self.folder.join("files")) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in files.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !is_hash(name.strip_suffix(".partial").unwrap_or(&name)) {
                continue;
            }
            let old = entry
                .metadata()
                .and_then(|about| about.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > TTL));
            if old {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

fn hash(reference: &str) -> &str {
    reference.strip_prefix(PREFIX).unwrap_or(reference)
}

fn is_hash(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid(reference: &str) -> bool {
    reference.strip_prefix(PREFIX).is_some_and(is_hash)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn write_owned(file: &Path, value: &str) -> io::Result<()> {
    let folder = file.parent().unwrap_or(file);
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let partial = file.with_extension("partial");
    match fs::remove_file(&partial) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut options = fs::OpenOptions::new();
    // Never follows or replaces something that is already there.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&partial)?.write_all(value.as_bytes())?;
    fs::rename(&partial, file)
}

impl SecretRequests {
    /// `salt` is the stored secret `secret-request-salt`.
    pub(crate) fn new(
        store: SecretStore,
        folder: PathBuf,
        salt: &[u8],
        records: Records,
        commands: Arc<dyn CommandSink>,
    ) -> Self {
        Self {
            disk: Arc::new(OnDisk {
                store,
                folder,
                key: hex(salt),
            }),
            records,
            commands,
            answering: Mutex::default(),
            consuming: Mutex::default(),
        }
    }

    async fn on_disk<T: Send + 'static>(
        &self,
        work: impl FnOnce(&OnDisk) -> T + Send + 'static,
    ) -> T {
        let disk = Arc::clone(&self.disk);
        blocking(move || work(&disk)).await
    }

    async fn card(
        &self,
        thread: &ThreadId,
        item: &TurnItemId,
    ) -> Result<Option<(Item, ProjectId, bool)>, SecretRequestError> {
        let (thread, item) = (thread.clone(), item.clone());
        self.records
            .store
            .read(move |conn| {
                let Some(OrchestrationV2TurnItem::SecretRequest(card)) =
                    reads::turn_item(conn, &item)?
                else {
                    return Ok(None);
                };
                if card.thread_id != thread {
                    return Ok(None);
                }
                let Some(owner) = reads::thread(conn, &thread)? else {
                    return Ok(None);
                };
                let run = match &card.run_id {
                    Some(run) => reads::run(conn, run)?,
                    None => None,
                };
                let working = run.is_some_and(|run| !ended(run.status));
                Ok(Some((card, owner.project_id, working)))
            })
            .await
            .map_err(|error| {
                tracing::warn!(%error, "could not read a secret request");
                failed(Reason::LoadFailed)
            })
    }

    pub(crate) async fn answer(
        &self,
        input: SecretRequestAnswerInput,
    ) -> Result<(), SecretRequestError> {
        let _one = self.answering.lock().await;
        let thread = &input.thread_id;
        let (card, project, working) = self
            .card(thread, &input.turn_item_id)
            .await?
            .ok_or_else(|| failed(Reason::NotFound))?;
        let (Some(run_id), Some(node_id)) = (card.run_id.clone(), card.node_id.clone()) else {
            return Err(failed(Reason::NotFound));
        };
        if card.secret_status != Status::Pending {
            return Err(failed(Reason::AlreadyAnswered));
        }
        if !working {
            return Err(failed(Reason::AgentStopped));
        }
        let values = match &input.answer {
            Answer::Decline(_) => None,
            // Password managers are not asked by this server.
            Answer::Reference(reference) if card.fields.is_none() => {
                return Err(SecretRequestError {
                    provider: Some(reference.reference.provider.to_string()),
                    ..failed(Reason::ReferenceUnreadable)
                });
            }
            answer => {
                Some(answer_values(&card, answer).ok_or_else(|| failed(Reason::FieldsMismatch))?)
            }
        };
        let saved = values.is_some();
        self.keep(&input.thread_id, &card, &project, values).await?;
        let status = if saved {
            Status::Saved
        } else {
            Status::Declined
        };
        let recorded = self
            .commands
            .dispatch(
                ServerCommand::SecretRequestRecord {
                    command_id: CommandId::new(format!("secret-request:{}:{status}", card.id))
                        .map_err(|_| failed(Reason::RecordFailed))?,
                    thread_id: input.thread_id.clone(),
                    run_id,
                    node_id,
                    turn_item_id: card.id.clone(),
                    label: card.label.clone(),
                    reason: card.reason.clone(),
                    url: card.url.clone(),
                    placeholder: card.placeholder.clone(),
                    delivery: card.delivery,
                    fields: card.fields.clone(),
                    secret_status: status,
                }
                .into(),
            )
            .await;
        if let Err(error) = recorded {
            tracing::warn!(%error, "could not record the answer to a secret request");
            if saved {
                // So the card can be answered again.
                self.clear(thread, &card).await;
            }
            return Err(failed(Reason::RecordFailed));
        }
        if !saved {
            return Ok(());
        }
        // The wait may have closed the card: nobody would learn of these values.
        let now = self
            .card(thread, &card.id)
            .await
            .map_err(|_| failed(Reason::RecordFailed))?;
        if now.is_some_and(|(card, ..)| card.secret_status != Status::Saved) {
            self.clear(thread, &card).await;
            return Err(failed(Reason::AgentStopped));
        }
        Ok(())
    }

    /// Writes the values as one step a dropped request does not cut short.
    async fn keep(
        &self,
        thread: &ThreadId,
        card: &Item,
        project: &ProjectId,
        values: Option<Vec<(Option<String>, String)>>,
    ) -> Result<(), SecretRequestError> {
        let (thread, project) = (thread.clone(), project.clone());
        let (id, fields) = (card.id.to_string(), field_names(card));
        self.on_disk(move |disk| {
            let Some(values) = values else {
                return disk.remove(&thread, &id, &fields);
            };
            let omitted: Vec<_> = fields
                .iter()
                .filter(|field| !values.iter().any(|(answered, _)| answered == *field))
                .cloned()
                .collect();
            disk.store(&thread, &id, &project, &values, &omitted)
                .inspect_err(|_| {
                    let _ = disk.remove(&thread, &id, &fields);
                })
        })
        .await
        .map_err(|error| {
            tracing::warn!(%error, "could not keep the answer to a secret request");
            failed(Reason::StoreFailed)
        })
    }

    async fn clear(&self, thread: &ThreadId, card: &Item) {
        let (thread, id, fields) = (thread.clone(), card.id.to_string(), field_names(card));
        let cleared = self
            .on_disk(move |disk| disk.remove(&thread, &id, &fields))
            .await;
        if let Err(error) = cleared {
            tracing::warn!(%error, "could not delete a secret request value");
        }
    }

    /// The reference of an answered request, while its value is still there.
    pub(crate) async fn saved_ref(&self, thread: &ThreadId, item: &TurnItemId) -> Option<String> {
        let (thread, item) = (thread.clone(), item.clone());
        self.on_disk(move |disk| {
            let reference = disk.reference(&thread, item.as_str(), None);
            let stored = disk.store.get(&OnDisk::name(&reference)).ok().flatten();
            stored.map(|_| reference)
        })
        .await
    }

    /// Reads a value and forgets it.
    pub(crate) async fn consume(
        &self,
        reference: &str,
        project: &ProjectId,
    ) -> Result<String, SecretRequestError> {
        let _one = self.consuming.lock().await;
        let (reference, project) = (reference.to_owned(), project.to_string());
        self.on_disk(move |disk| disk.consume(&reference, &project))
            .await
            .map_err(failed)
    }

    /// Moves the values of a saved `file` request to files, one per field.
    pub(crate) async fn save_to_file(
        &self,
        thread: &ThreadId,
        item: &TurnItemId,
    ) -> Result<Saved, SecretRequestError> {
        let (card, project, _) = self
            .card(thread, item)
            .await?
            // Only a card that said the agent's commands can read the value may write it out.
            .filter(|(card, ..)| card.secret_status == Status::Saved && card.delivery.is_some())
            .ok_or_else(|| failed(Reason::NotAFileRequest))?;
        let _one = self.consuming.lock().await;
        let (thread, project) = (thread.clone(), project.to_string());
        self.on_disk(move |disk| {
            let id = card.id.as_str();
            let Some(fields) = &card.fields else {
                let reference = disk.reference(&thread, id, None);
                return disk.deliver(&reference, &project).map(Saved::File);
            };
            let mut files = IndexMap::new();
            for field in fields {
                let reference = disk.reference(&thread, id, Some(&field.name));
                match disk.deliver(&reference, &project) {
                    Ok(file) => {
                        files.insert(field.name.clone(), file);
                    }
                    // Left empty, so never stored.
                    Err(Reason::RefUnavailable) if field.optional.is_some() => {}
                    Err(reason) => return Err(reason),
                }
            }
            Ok(Saved::Files(files))
        })
        .await
        .map_err(failed)
    }

    /// Writes a pasted secret to a file and gives its path. The same key again gives the file the
    /// first call wrote, unchanged.
    pub(crate) async fn save_pasted(
        &self,
        thread: &ThreadId,
        namespace: &str,
        key: &str,
        value: String,
    ) -> Result<String, SecretRequestError> {
        let _one = self.consuming.lock().await;
        let (thread, item) = (thread.clone(), format!("pasted\0{namespace}\0{key}"));
        self.on_disk(move |disk| {
            let file = disk.file(&disk.reference(&thread, &item, None));
            if !file.exists() {
                write_owned(&file, &value).map_err(|_| Reason::StoreFailed)?;
            }
            Ok(file.to_string_lossy().into_owned())
        })
        .await
        .map_err(failed)
    }

    /// Deletes what nobody used, now and every hour while something is kept.
    pub(crate) async fn sweep(&self) {
        loop {
            let swept = self.on_disk(OnDisk::sweep).await;
            if let Err(error) = swept {
                tracing::warn!(%error, "could not sweep old secrets");
            }
            tokio::time::sleep(SWEEP_EVERY).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(folder: &Path) -> OnDisk {
        OnDisk {
            store: SecretStore::open(folder).unwrap(),
            folder: folder.to_owned(),
            key: "00".to_owned(),
        }
    }

    #[test]
    fn a_value_is_used_once_and_only_by_its_project() {
        let folder = tempfile::tempdir().unwrap();
        let disk = disk(folder.path());
        let thread = ThreadId::new("thread".to_owned()).unwrap();
        let project = ProjectId::new("project".to_owned()).unwrap();
        let values = [(None, "value".to_owned())];
        disk.store(&thread, "item", &project, &values, &[]).unwrap();
        let reference = disk.reference(&thread, "item", None);
        assert_eq!(
            disk.consume(&reference, "other"),
            Err(Reason::RefUnavailable)
        );
        assert_eq!(disk.consume(&reference, "project"), Ok("value".to_owned()));
        assert_eq!(
            disk.consume(&reference, "project"),
            Err(Reason::RefUnavailable)
        );
        assert_eq!(
            disk.consume("secret-ref:../x", "project"),
            Err(Reason::InvalidRef)
        );
    }

    #[test]
    fn a_delivered_file_leaves_the_store_and_survives_a_second_call() {
        let folder = tempfile::tempdir().unwrap();
        let disk = disk(folder.path());
        let thread = ThreadId::new("thread".to_owned()).unwrap();
        let project = ProjectId::new("project".to_owned()).unwrap();
        let values = [(Some("a".to_owned()), "value".to_owned())];
        disk.store(&thread, "item", &project, &values, &[]).unwrap();
        let reference = disk.reference(&thread, "item", Some("a"));
        let file = disk.deliver(&reference, "project").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "value");
        assert_eq!(
            disk.read(&reference, "project"),
            Err(Reason::RefUnavailable)
        );
        assert_eq!(disk.deliver(&reference, "project").unwrap(), file);
    }
}
