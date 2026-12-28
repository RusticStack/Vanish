//! The computer a chat moves to: it takes the files, makes the checkout and the chat, and lets its
//! agent go on. Every step may be cut off and asked for again.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bytes::{Buf as _, Bytes};
use http::{Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use hyper::body::Incoming;
use tokio::io::AsyncWriteExt as _;
use tokio::sync::{OnceCell, watch};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;
use vanish_assets::Assets;
use vanish_contracts::{
    ChatAttachment, CommandId, EnvironmentId, MessageId, OrchestrationV2Actor,
    OrchestrationV2Command, OrchestrationV2CommandMessageDispatch,
    OrchestrationV2CommandThreadCreate, OrchestrationV2CreationSource, OrchestrationV2ImportedTurn,
    OrchestrationV2LinkedSender, OrchestrationV2ThreadReference, ProjectId, ThreadId,
};
use vanish_core::model::Error;
use vanish_core::store::moved::{MovedChat, MovedMessage};
use vanish_core::store::reads;
use vanish_core::threads::Threads;
use vanish_db::rusqlite::{Connection, OptionalExtension as _, params};
use vanish_git::moves::{Applied, AppliedBranch, ApplyInput, MAX_BUNDLE_BYTES, MoveGit};
use vanish_http::{Body, empty};

use super::{
    CHECK, Choice, Entry, GitWork, HOLD_SECONDS, MAX_ATTACHMENTS, MAX_FILES, MAX_MANIFEST,
    MOVE_RESERVE, Manifest, Ownership, PATH, Prospect, Question, Source, Status, Target, What,
    is_move_id, moved_thread_id, scratch, targets,
};
use crate::Host;
use crate::http::{answer_json, read_json, refuse};

/// How long an upload may stand still.
const STALLED: Duration = Duration::from_secs(60);
/// Files nobody asked to land. Only the receipt survives.
const ABANDONED: i64 = 24 * 60 * 60 * 1000;

const CANCELLED: &str = "The move was cancelled.";

/// A landing under way.
#[derive(Clone)]
struct Landing {
    cancel: CancellationToken,
    done: watch::Receiver<bool>,
}

struct Inner {
    here: EnvironmentId,
    host: Arc<dyn Host>,
    threads: Threads,
    assets: Assets,
    git: MoveGit,
    landings: Mutex<HashMap<String, Landing>>,
    recovered: OnceCell<()>,
    tasks: TaskTracker,
    stop: CancellationToken,
}

/// Clones share the moves under way.
#[derive(Clone)]
pub(super) struct Arrivals(Arc<Inner>);

/// What is written down of a move here.
struct Row {
    state: String,
    thread_id: Option<String>,
    message: Option<String>,
    updated_at: i64,
}

fn row(conn: &Connection, id: &str) -> Result<Option<Row>, Error> {
    let found = conn
        .prepare_cached(
            "SELECT state, thread_id, message, updated_at FROM peer_moves WHERE id = ?1",
        )?
        .query_row([id], |row| {
            Ok(Row {
                state: row.get(0)?,
                thread_id: row.get(1)?,
                message: row.get(2)?,
                updated_at: row.get(3)?,
            })
        })
        .optional()?;
    Ok(found)
}

fn status_of(row: Option<Row>) -> Status {
    let Some(row) = row else {
        return Status::Unknown;
    };
    match (row.state.as_str(), row.thread_id.map(ThreadId::new)) {
        ("imported" | "landed", Some(Ok(thread_id))) => Status::Landed { thread_id },
        ("received", _) => Status::Received,
        ("landing", _) => Status::Landing,
        ("failed", _) => Status::Failed {
            message: row.message.unwrap_or_default(),
        },
        ("cancelled", _) => Status::Cancelled,
        _ => Status::Unknown,
    }
}

fn retained_uploads(conn: &Connection, now: i64) -> Result<HashSet<String>, Error> {
    // The sender may be offline indefinitely. Never erase proof of which side won.
    conn.execute(
        "UPDATE peer_moves SET state = 'failed', updated_at = ?1,
          message = 'The uploaded files expired before the move was confirmed.'
         WHERE state = 'received' AND updated_at < ?2",
        params![now, now - ABANDONED],
    )?;
    let mut statement = conn.prepare("SELECT id FROM peer_moves WHERE state = 'received'")?;
    let ids = statement.query_map([], |row| row.get::<_, String>(0))?;
    Ok(ids.collect::<Result<_, _>>()?)
}

/// Why something did not work. The text is shown on the computer the chat comes from.
struct Trouble(String);

impl From<Error> for Trouble {
    fn from(error: Error) -> Self {
        tracing::warn!(%error, "a chat could not be taken in");
        Self(error.to_string())
    }
}

impl From<io::Error> for Trouble {
    fn from(error: io::Error) -> Self {
        tracing::warn!(%error, "the files of a moving chat could not be used");
        Self(format!("Its files could not be stored there: {error}"))
    }
}

enum Taken {
    Checkout(Box<Applied>),
    Folder(PathBuf),
}

/// What a landing made so far.
#[derive(Default)]
struct Made {
    workspace: Option<Taken>,
    attachments: Vec<String>,
}

/// The place a chat works in here.
#[derive(Debug, Clone, Default)]
struct Workspace {
    project_id: Option<ProjectId>,
    path: Option<String>,
    branch: Option<String>,
}

/// A request body read in pieces of a wanted size.
struct Reader {
    body: Incoming,
    held: Bytes,
    received: u64,
    first: Option<Instant>,
}

impl Reader {
    /// Up to `most` bytes, at least one.
    async fn some(&mut self, most: u64) -> io::Result<Bytes> {
        while self.held.is_empty() {
            let frame = tokio::time::timeout(STALLED, self.body.frame())
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
                .ok_or(io::ErrorKind::UnexpectedEof)?
                .map_err(io::Error::other)?;
            self.held = frame.into_data().unwrap_or_default();
            if !self.held.is_empty() {
                self.first.get_or_insert_with(Instant::now);
                self.received += self.held.len() as u64;
            }
        }
        let most = usize::try_from(most)
            .unwrap_or(usize::MAX)
            .min(self.held.len());
        Ok(self.held.split_to(most))
    }

    async fn exactly(&mut self, size: u32) -> io::Result<Vec<u8>> {
        let mut read = Vec::new();
        while read.len() < size as usize {
            let more = self.some(u64::from(size) - read.len() as u64).await?;
            read.extend_from_slice(&more);
        }
        Ok(read)
    }

    async fn save_to(&mut self, path: &Path, size: u64) -> io::Result<()> {
        let mut file = tokio::fs::File::create_new(path).await?;
        let mut left = size;
        while left > 0 {
            let mut more = self.some(left).await?;
            left -= more.len() as u64;
            while more.has_remaining() {
                file.write_all_buf(&mut more).await?;
            }
        }
        file.flush().await
    }
}

fn read_manifest(bytes: &[u8]) -> Result<Manifest, Trouble> {
    let text = std::str::from_utf8(bytes).map_err(|error| Trouble(error.to_string()))?;
    vanish_contracts::json::from_str(text).map_err(|error| Trouble(error.to_string()))
}

fn matches_target(manifest: &Manifest, here: &EnvironmentId) -> bool {
    let Some(target) = manifest.target.as_deref() else {
        return false;
    };
    target.environment_id == *here
        && target.instance_id == manifest.model_selection.instance_id
        && target.model == manifest.model_selection.model
        && target.runtime_mode == manifest.runtime_mode
        && target.interaction_mode == manifest.interaction_mode
        && target.project.as_ref().map(|p| &p.id) == manifest.project_id.as_ref()
        && target.repository.is_some() == manifest.project_id.is_some()
        && manifest.work.is_some() == manifest.project_id.is_some()
}

fn is_sensible(manifest: &Manifest) -> bool {
    let mut sizes = (0_u64, 0_u64, 0_u64);
    let mut bundles = 0;
    for entry in &manifest.files {
        let total = match &entry.what {
            What::Bundle => {
                bundles += 1;
                &mut sizes.0
            }
            What::File { .. } => &mut sizes.1,
            What::Attachment { .. } => &mut sizes.2,
            What::Folder { .. } if entry.size == 0 => continue,
            What::Folder { .. } => return false,
        };
        *total = total.saturating_add(entry.size);
    }
    bundles == usize::from(manifest.work.is_some())
        && manifest.files.len() <= MAX_FILES
        && sizes.0 <= MAX_BUNDLE_BYTES
        && sizes.1 <= scratch::MAX_BYTES
        && sizes.2 <= MAX_ATTACHMENTS
        && attachments_match(&manifest.files, &manifest.messages)
}

/// One part may be referenced by several messages, never the other way round.
fn attachments_match(files: &[Entry], messages: &[MovedMessage]) -> bool {
    let mut parts = HashMap::new();
    for file in files {
        if let What::Attachment { id } = &file.what
            && parts.insert(id.as_str(), (file.size, false)).is_some()
        {
            return false;
        }
    }
    for attachment in messages.iter().flat_map(|message| &message.attachments) {
        let Some((declared, used)) = parts.get_mut(id_of(attachment)) else {
            return false;
        };
        if Some(*declared) != attachment_size(attachment) {
            return false;
        }
        *used = true;
    }
    parts.values().all(|(_, used)| *used)
}

fn attachment_size(attachment: &ChatAttachment) -> Option<u64> {
    match attachment {
        ChatAttachment::Image(a) => Some(a.size_bytes),
        ChatAttachment::File(a) => Some(a.size_bytes),
        ChatAttachment::Unknown(_) => None,
    }
}

struct Copies {
    folder: PathBuf,
    bytes: u64,
    files: Vec<ChatAttachment>,
}

fn attachment_copies(
    messages: &mut [MovedMessage],
    destination: impl Fn(&ChatAttachment) -> Option<(ChatAttachment, PathBuf)>,
) -> Result<Option<Copies>, Trouble> {
    let invalid = || Trouble("The move contains an invalid attachment.".to_owned());
    let mut names = HashSet::new();
    let mut files = Vec::new();
    let mut bytes = 0_u64;
    for attachment in messages.iter_mut().flat_map(|m| &mut m.attachments) {
        let (taken, path) = destination(attachment).ok_or_else(invalid)?;
        // Display names can differ between messages even when the bytes have one destination.
        let original = std::mem::replace(attachment, taken);
        if names.insert(path) {
            bytes = bytes.saturating_add(attachment_size(&original).ok_or_else(invalid)?);
            files.push(original);
            if bytes > MAX_ATTACHMENTS || files.len() > MAX_FILES {
                return Err(invalid());
            }
        }
    }
    let Some(path) = names.iter().next() else {
        return Ok(None);
    };
    let folder = path.parent().ok_or_else(invalid)?.to_owned();
    Ok(Some(Copies {
        folder,
        bytes,
        files,
    }))
}

/// A bundle's compressed size cannot predict a full checkout or its submodules.
fn space_for(free: Option<u64>, required: u64) -> Result<(), &'static str> {
    match free {
        None => {
            Err("The destination could not check free disk space. Check its storage and retry.")
        }
        Some(bytes) if bytes.saturating_sub(required) < MOVE_RESERVE => {
            Err("The destination needs more free disk space for this move. Free space and retry.")
        }
        Some(_) => Ok(()),
    }
}

fn internal(error: &Error) -> Response<Body> {
    tracing::error!(%error, "a move of a chat could not be answered");
    refuse(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string())
}

impl Arrivals {
    pub(super) fn new(
        here: EnvironmentId,
        host: Arc<dyn Host>,
        threads: Threads,
        assets: Assets,
        tasks: TaskTracker,
        stop: CancellationToken,
    ) -> Self {
        let git = MoveGit::new(host.git());
        let landings = Mutex::default();
        Self(Arc::new(Inner {
            here,
            host,
            threads,
            assets,
            git,
            landings,
            recovered: OnceCell::new(),
            tasks,
            stop,
        }))
    }

    fn folder(&self, id: &str) -> PathBuf {
        self.0.host.moves_dir().join(format!("in-{id}"))
    }

    async fn receipt(&self, id: &str) -> Result<Option<Row>, Error> {
        let id = id.to_owned();
        self.0
            .threads
            .env()
            .store
            .read(move |conn| row(conn, &id))
            .await
    }

    async fn status(&self, id: &str) -> Result<Status, Error> {
        self.receipt(id).await.map(status_of)
    }

    /// Answers a request below [`PATH`].
    pub(super) async fn answer(&self, request: Request<Incoming>) -> Response<Body> {
        let rest = request
            .uri()
            .path()
            .strip_prefix(PATH)
            .unwrap_or_default()
            .to_owned();
        let (id, action) = rest.split_once('/').unwrap_or((&rest, ""));
        if matches!(
            (request.method(), action),
            (&Method::PUT | &Method::DELETE, "") | (&Method::POST, "land" | "withdraw")
        ) && let Err(error) = self.recover().await
        {
            return internal(&error);
        }
        let answered = match (request.method(), id, action) {
            (&Method::POST, CHECK, "") => return self.check(request.into_body()).await,
            (_, id, _) if !is_move_id(id) => return empty(StatusCode::NOT_FOUND),
            (&Method::PUT, id, "") => return self.receive(id, request.into_body()).await,
            (&Method::POST, id, "land") => self.land(id).await,
            (&Method::POST, id, "status" | "withdraw") => {
                let check: Ownership = match read_json(request.into_body()).await {
                    Ok(check) => check,
                    Err(response) => return response,
                };
                if check.destination != self.0.here {
                    return refuse(StatusCode::CONFLICT, "That move is for another computer.");
                }
                let Some(thread) = moved_thread_id(&check.source, id) else {
                    return empty(StatusCode::BAD_REQUEST);
                };
                self.ownership(id, thread, action == "withdraw").await
            }
            (&Method::DELETE, id, "") => self.cancel(id).await,
            _ => return empty(StatusCode::NOT_FOUND),
        };
        answered.map_or_else(|error| internal(&error), |status| answer_json(&status))
    }

    async fn ownership(&self, id: &str, thread: ThreadId, withdraw: bool) -> Result<Status, Error> {
        let move_id = id.to_owned();
        let status = self
            .0
            .threads
            .env()
            .store
            .read(move |conn| {
                // Older versions forgot the receipt after 30 days, but the imported chat stays.
                if reads::thread(conn, &thread)?.is_some() {
                    return Ok(Status::Landed { thread_id: thread });
                }
                Ok(status_of(row(conn, &move_id)?))
            })
            .await?;
        if withdraw && matches!(status, Status::Unknown | Status::Received | Status::Landing) {
            self.cancel(id).await
        } else {
            Ok(status)
        }
    }

    async fn check(&self, body: Incoming) -> Response<Body> {
        let question = match read_json(body).await {
            Ok(question) => question,
            Err(response) => return response,
        };
        let prospect = self.prospect(&question).await;
        prospect.map_or_else(|error| internal(&error), |prospect| answer_json(&prospect))
    }

    /// Whether such a chat can come here, and to which projects.
    async fn prospect(&self, question: &Question) -> Result<Prospect, Error> {
        let host = &self.0.host;
        let store = &self.0.threads.env().store;
        let refusal = |message: String| {
            Ok(Prospect {
                refusal: Some(message),
                ..Prospect::default()
            })
        };
        let mut projects = Vec::new();
        if let Some(repository) = &question.repository {
            let candidates = if let Some(id) = &question.project_id {
                let id = id.clone();
                let project = store.read(move |conn| reads::project(conn, &id)).await?;
                project.into_iter().collect()
            } else {
                store.read(reads::projects).await?
            };
            let mut candidates = candidates
                .into_iter()
                .filter(|project| project.deleted_at.is_none())
                .enumerate();
            let mut checks = tokio::task::JoinSet::new();
            let mut matching = Vec::new();
            let confirmed = question.project_id.is_some();
            loop {
                // Leave room for normal Git use while the picker checks other projects.
                while checks.len() < 2
                    && let Some((index, project)) = candidates.next()
                {
                    let host = Arc::clone(host);
                    checks.spawn(async move {
                        let folder = project.workspace_root;
                        let key = if confirmed {
                            host.repository(folder.clone()).await
                        } else {
                            host.candidate_repository(folder.clone()).await
                        };
                        (
                            index,
                            key,
                            Choice {
                                id: project.project_id,
                                title: project.title,
                                workspace_root: folder,
                            },
                        )
                    });
                }
                let Some(answer) = checks.join_next().await else {
                    break;
                };
                let Ok((index, key, choice)) = answer else {
                    return refusal("Could not check the destination repositories.".to_owned());
                };
                if key.as_ref() == Some(repository) {
                    matching.push((index, choice));
                }
            }
            matching.sort_unstable_by_key(|(index, _)| *index);
            projects.extend(matching.into_iter().map(|(_, choice)| choice));
            if question.project_id.is_some() && projects.is_empty() {
                return refusal(targets::CHANGED.to_owned());
            }
        } else if question.project_id.is_some() {
            return refusal(targets::CHANGED.to_owned());
        }
        let Ok(settings) = host.provider_settings() else {
            return refusal("Could not check the destination account settings.".to_owned());
        };
        let mut scratch = None;
        if question.repository.is_none() {
            // Asking for options must not create a No project folder on every other machine.
            for id in settings.project_settings_overrides.keys() {
                if host.is_scratch_project(id).await {
                    scratch = Some(id);
                    break;
                }
            }
        }
        let providers = host.providers();
        let offers = |project: Option<&Choice>| {
            let blocked = project
                .map(|p| &p.id)
                .or(scratch)
                .and_then(|id| host.project_blocked(id));
            question.offers(
                &self.0.here,
                &providers,
                &settings,
                project,
                scratch,
                blocked.as_deref(),
            )
        };
        let mut targets = if projects.is_empty() {
            offers(None)
        } else {
            projects.iter().flat_map(|p| offers(Some(p))).collect()
        };
        if targets.is_empty() {
            let provider = provider_name(question.driver.as_str());
            return refusal(format!(
                "No {provider} account is confirmed signed in on {}. Check the accounts there.",
                host.label()
            ));
        }
        if question.repository.is_some() && projects.is_empty() {
            targets.clear();
        }
        Ok(Prospect {
            projects,
            targets,
            refusal: None,
        })
    }

    async fn validate(&self, target: &Target) -> Result<(), Trouble> {
        let question = Question::for_target(target);
        self.prospect(&question)
            .await?
            .verify(target)
            .map_err(Trouble)
    }

    pub(super) async fn check_import(&self, id: &ThreadId) -> Result<(), String> {
        let id = id.clone();
        let pending = self
            .0
            .threads
            .env()
            .store
            .read(move |conn| {
                Ok(reads::thread(conn, &id)?.and_then(|thread| thread.imported_turn.flatten()))
            })
            .await
            .map_err(|error| error.to_string())?;
        // A replay of an accepted command still goes to its receipt. A stale second click
        // is refused in the dispatch transaction.
        if let Some(target) = pending.and_then(|turn| turn.target) {
            self.validate(&target).await.map_err(|error| error.0)?;
        }
        Ok(())
    }

    /// A retry can replace a completed upload, never one that changed while this body arrived.
    async fn receive(&self, id: &str, body: Incoming) -> Response<Body> {
        let receipt = match self.receipt(id).await {
            Ok(row) => row,
            Err(error) => return internal(&error),
        };
        let previous = receipt.as_ref().map(|row| row.updated_at);
        match status_of(receipt) {
            Status::Unknown if previous.is_none() => {}
            Status::Received => {}
            Status::Cancelled => return refuse(StatusCode::CONFLICT, CANCELLED),
            status => return answer_json(&status),
        }
        let part = self
            .0
            .host
            .moves_dir()
            .join(format!("part-{}", Uuid::new_v4().simple()));
        let started = Instant::now();
        let mut reader = Reader {
            body,
            held: Bytes::new(),
            received: 0,
            first: None,
        };
        let received = self.store(id, previous, &part, &mut reader).await;
        tracing::debug!(
            move_id = id,
            elapsed = ?started.elapsed(),
            received_bytes = reader.received,
            first_received = ?reader.first.map(|at| at.duration_since(started)),
            complete = matches!(received, Ok(Ok(Status::Received))),
            "move reception ended"
        );
        drop(reader);
        if !matches!(received, Ok(Ok(Status::Received)))
            && let Err(error) = tokio::fs::remove_dir_all(&part).await
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not remove the files of a move that broke off");
        }
        match received {
            Ok(Ok(status)) => answer_json(&status),
            Ok(Err(message)) => refuse(StatusCode::BAD_REQUEST, message),
            Err(Trouble(message)) => refuse(StatusCode::INTERNAL_SERVER_ERROR, &message),
        }
    }

    async fn store(
        &self,
        id: &str,
        previous: Option<i64>,
        part: &Path,
        reader: &mut Reader,
    ) -> Result<Result<Status, &'static str>, Trouble> {
        const INVALID: &str = "The other computer could not read this move. Update Vanish on both.";
        tokio::fs::create_dir_all(part).await?;
        let size = reader.exactly(4).await?;
        let size = <[u8; 4]>::try_from(size)
            .map(u32::from_be_bytes)
            .unwrap_or(u32::MAX);
        if size > MAX_MANIFEST {
            return Ok(Err(INVALID));
        }
        let text = reader.exactly(size).await?;
        let Ok(manifest) = read_manifest(&text) else {
            return Ok(Err(INVALID));
        };
        if !matches_target(&manifest, &self.0.here)
            || !is_sensible(&manifest)
            || moved_thread_id(&manifest.source, id).is_none()
        {
            return Ok(Err(INVALID));
        }
        let required = manifest.files.iter().fold(u64::from(size), |bytes, file| {
            bytes.saturating_add(file.size)
        });
        let staging = self.0.host.free_bytes(self.0.host.moves_dir()).await;
        if let Err(message) = space_for(staging, required) {
            return Ok(Err(message));
        }
        tokio::fs::write(part.join("manifest.json"), text).await?;
        for (index, entry) in manifest.files.iter().enumerate() {
            if !matches!(entry.what, What::Folder { .. }) {
                reader
                    .save_to(&part.join(index.to_string()), entry.size)
                    .await?;
            }
        }

        let (id, part, folder) = (id.to_owned(), part.to_path_buf(), self.folder(id));
        let source = manifest.source;
        let store = &self.0.threads.env().store;
        let status = store
            .transact(move |tx| {
                commit_upload(
                    tx.conn(),
                    &id,
                    &source,
                    &part,
                    &folder,
                    previous,
                    crate::now().epoch_millis(),
                )
            })
            .await??;
        Ok(status.ok_or("Another upload of this move finished first. Try the move again."))
    }

    /// Lets a move that has arrived become a chat, and says where that is after a while.
    async fn land(&self, id: &str) -> Result<Status, Error> {
        let status = self.status(id).await?;
        if !matches!(status, Status::Received | Status::Landing) {
            return Ok(status);
        }
        let mut landing = self.landing(id);
        let held = Duration::from_secs(HOLD_SECONDS);
        let _ = tokio::time::timeout(held, landing.done.wait_for(|done| *done)).await;
        self.status(id).await
    }

    /// The landing under way, or a new one.
    fn landing(&self, id: &str) -> Landing {
        let mut landings = self
            .0
            .landings
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(landing) = landings.get(id) {
            return landing.clone();
        }
        let (told, done) = watch::channel(false);
        let landing = Landing {
            cancel: self.0.stop.child_token(),
            done,
        };
        landings.insert(id.to_owned(), landing.clone());
        let (this, id, cancel) = (self.clone(), id.to_owned(), landing.cancel.clone());
        self.0.tasks.spawn(async move {
            if let Err(error) = this.bring_down(&id, &cancel).await {
                tracing::error!(%error, "the state of a move could not be written down");
            }
            let mut landings = this
                .0
                .landings
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            landings.remove(&id);
            drop(landings);
            let _ = told.send(true);
        });
        landing
    }

    async fn bring_down(&self, id: &str, cancel: &CancellationToken) -> Result<(), Error> {
        let taken = self
            .update(
                id,
                "state = 'received'",
                "state = 'landing', message = NULL",
                Vec::new(),
            )
            .await?;
        if !taken {
            return Ok(());
        }
        let mut made = Made::default();
        let landed = self.make(id, cancel, &mut made).await;
        let Err(Trouble(message)) = landed else {
            self.forget_files(id).await;
            return Ok(());
        };
        self.undo(made).await;
        if self.0.stop.is_cancelled() {
            // Not its failure: it is asked to land again once this server is back.
            self.update(id, "state = 'landing'", "state = 'received'", Vec::new())
                .await?;
            return Ok(());
        }
        let set = if cancel.is_cancelled() {
            "state = 'cancelled', message = ?3"
        } else {
            "state = 'failed', message = ?3"
        };
        self.update(id, "state = 'landing'", set, vec![message])
            .await?;
        self.forget_files(id).await;
        Ok(())
    }

    /// Changes the row while it is as expected.
    async fn update(
        &self,
        id: &str,
        expected: &str,
        set: &str,
        values: Vec<String>,
    ) -> Result<bool, Error> {
        let sql =
            format!("UPDATE peer_moves SET {set}, updated_at = ?2 WHERE id = ?1 AND {expected}");
        let id = id.to_owned();
        self.0
            .threads
            .env()
            .store
            .transact(move |tx| {
                let now = crate::now().epoch_millis().to_string();
                let values = [id, now].into_iter().chain(values);
                let values = vanish_db::rusqlite::params_from_iter(values);
                Ok(tx.conn().execute(&sql, values)? == 1)
            })
            .await
    }

    async fn forget_files(&self, id: &str) {
        if let Err(error) = tokio::fs::remove_dir_all(self.folder(id)).await
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not remove the files of a move");
        }
    }

    async fn undo(&self, made: Made) {
        match made.workspace {
            Some(Taken::Checkout(applied)) => applied.undo().await,
            Some(Taken::Folder(folder)) => {
                if let Err(error) = tokio::fs::remove_dir_all(&folder).await {
                    tracing::warn!(%error, "could not remove the folder of a move that failed");
                }
            }
            None => {}
        }
        if let Err(error) = self.0.assets.remove_attachments(made.attachments).await {
            tracing::warn!(%error, "could not remove the attachments of a move that failed");
        }
    }

    async fn make(
        &self,
        id: &str,
        cancel: &CancellationToken,
        made: &mut Made,
    ) -> Result<(), Trouble> {
        let started = Instant::now();
        let folder = self.folder(id);
        let text = tokio::fs::read(folder.join("manifest.json")).await?;
        let mut manifest = read_manifest(&text)?;
        let thread_id = moved_thread_id(&manifest.source, id)
            .ok_or_else(|| Trouble("The move has no valid id.".to_owned()))?;
        if !matches_target(&manifest, &self.0.here) || !is_sensible(&manifest) {
            return Err(Trouble(targets::UPDATE.to_owned()));
        }
        let target = manifest
            .target
            .as_deref()
            .ok_or_else(|| Trouble(targets::UPDATE.to_owned()))?;
        let checkout = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Trouble(CANCELLED.to_owned())),
            slot = self.0.host.reserve_checkout() => slot,
        };
        self.validate(target).await?;

        let files: Vec<(What, PathBuf)> = manifest
            .files
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.what.clone(), folder.join(index.to_string())))
            .collect();
        let workspace = match (&target.project, &manifest.work) {
            (Some(project), Some(work)) => {
                let bundle = manifest
                    .files
                    .iter()
                    .find(|f| f.what == What::Bundle)
                    .map_or(0, |f| f.size);
                let free = self
                    .0
                    .host
                    .free_bytes(PathBuf::from(&project.workspace_root))
                    .await;
                space_for(free, bundle).map_err(|why| Trouble(why.to_owned()))?;
                self.check_out(id, project, work, &files, cancel, made)
                    .await?
            }
            _ => {
                let scratch_bytes = manifest
                    .files
                    .iter()
                    .filter(|f| matches!(f.what, What::File { .. }))
                    .fold(0_u64, |total, file| total.saturating_add(file.size));
                self.unpack(
                    id,
                    &thread_id,
                    &manifest.title,
                    files.clone(),
                    scratch_bytes,
                    made,
                )
                .await?
            }
        };
        if cancel.is_cancelled() {
            return Err(Trouble(CANCELLED.to_owned()));
        }
        drop(checkout);
        self.take_attachments(&thread_id, &mut manifest, &files, made)
            .await?;
        if cancel.is_cancelled() {
            return Err(Trouble(CANCELLED.to_owned()));
        }

        // Applying the bundle and copying attachments can take minutes.
        let target = manifest
            .target
            .as_deref()
            .ok_or_else(|| Trouble(targets::UPDATE.to_owned()))?;
        self.validate(target).await?;
        let chat = self.chat(manifest, thread_id.clone(), workspace)?;
        let row_id = id.to_owned();
        let thread = thread_id.as_str().to_owned();
        let created = self
            .0
            .threads
            .env()
            .store
            .transact(move |tx| {
                let now = crate::now();
                let created = tx.import_moved(chat, now)?;
                tx.conn().execute(
                    "UPDATE peer_moves SET state = 'imported', thread_id = ?2, updated_at = ?3,
                       turn_saved = 1
                     WHERE id = ?1",
                    params![row_id, thread, now.epoch_millis()],
                )?;
                Ok(created)
            })
            .await?;
        if !created {
            // An earlier try made the chat, with a checkout of its own.
            self.undo(std::mem::take(made)).await;
        }
        tracing::debug!(move_id = id, elapsed = ?started.elapsed(), created, "imported a move");
        self.go_on(id, thread_id).await;
        Ok(())
    }

    async fn check_out(
        &self,
        id: &str,
        project: &Choice,
        work: &GitWork,
        files: &[(What, PathBuf)],
        cancel: &CancellationToken,
        made: &mut Made,
    ) -> Result<Workspace, Trouble> {
        let project_id = &project.id;
        let settings = self.0.host.worktrees(project_id);
        let Some(directory) = settings.directory else {
            return Err(Trouble(
                "This environment's worktree location is not usable. Fix it in Settings → Storage."
                    .to_owned(),
            ));
        };
        let repo_root = PathBuf::from(&project.workspace_root);
        let bundle = files.iter().find(|(what, _)| *what == What::Bundle);
        let bundle_path = bundle.map(|(_, path)| path.clone()).unwrap_or_default();
        // Worktree paths are stored trimmed, so the folder must not end in a space the branch has.
        // A branch that trims to "." would name the parent itself.
        let name = work.branch.as_deref().unwrap_or_default().replace('/', "-");
        let name = match name.trim() {
            "" | "." | ".." => format!("handoff-{id}"),
            name => name.to_owned(),
        };
        let parent = directory.join(repo_root.file_name().unwrap_or_default());
        let preferred = parent.join(&name);
        // An earlier move of the same branch may still have its checkout there.
        let worktree_path = if tokio::fs::symlink_metadata(&preferred).await.is_ok() {
            parent.join(format!("{name}-{}", &id[..8]))
        } else {
            preferred
        };
        let available = self.0.host.free_bytes(parent).await;
        space_for(available, 0).map_err(|why| Trouble(why.to_owned()))?;
        let path = worktree_path.to_string_lossy().into_owned();
        let places = vec![project.workspace_root.clone(), path.clone()];
        self.update(
            id,
            "state = 'landing'",
            "repo_root = ?3, worktree = ?4",
            places,
        )
        .await?;
        let input = ApplyInput {
            repo_root,
            worktree_path,
            move_id: id.to_owned(),
            bundle_path,
            branch: work.branch.clone(),
            tip: work.tip.clone(),
            snapshot: work.snapshot.clone(),
            submodules: settings.submodules,
            extras: work
                .subagents
                .iter()
                .map(|extra| AppliedBranch {
                    branch: extra.name.clone(),
                    commit: extra.commit.clone(),
                })
                .collect(),
        };
        let applied = self
            .0
            .git
            .apply_with_space(input, cancel, |folder, bytes| {
                let host = Arc::clone(&self.0.host);
                async move { space_for(host.free_bytes(folder).await, bytes) }
            })
            .await
            .map_err(|error| Trouble(error.to_string()))?;
        let branch = applied.branch.clone();
        made.workspace = Some(Taken::Checkout(Box::new(applied)));
        Ok(Workspace {
            project_id: Some(project_id.clone()),
            path: Some(path),
            branch,
        })
    }

    async fn unpack(
        &self,
        id: &str,
        thread_id: &ThreadId,
        title: &str,
        files: Vec<(What, PathBuf)>,
        scratch_bytes: u64,
        made: &mut Made,
    ) -> Result<Workspace, Trouble> {
        let host = &self.0.host;
        let project = host.scratch_project().await.map_err(Trouble)?;
        let folder = host
            .scratch_folder(&project, thread_id, title)
            .await
            .map_err(Trouble)?
            .ok_or_else(|| Trouble("Could not create a No project folder.".to_owned()))?;
        made.workspace = Some(Taken::Folder(PathBuf::from(&folder)));
        let free = host.free_bytes(PathBuf::from(&folder)).await;
        space_for(free, scratch_bytes).map_err(|why| Trouble(why.to_owned()))?;
        self.update(
            id,
            "state = 'landing'",
            "worktree = ?3",
            vec![folder.clone()],
        )
        .await?;
        let place = PathBuf::from(&folder);
        tokio::task::spawn_blocking(move || scratch::place(&place, &files))
            .await
            .map_err(|error| Trouble(error.to_string()))?
            .map_err(Trouble)?;
        Ok(Workspace {
            project_id: Some(project),
            path: Some(folder),
            branch: None,
        })
    }

    /// Stores the files of the messages, and gives the messages their ids here.
    async fn take_attachments(
        &self,
        thread_id: &ThreadId,
        manifest: &mut Manifest,
        files: &[(What, PathBuf)],
        made: &mut Made,
    ) -> Result<(), Trouble> {
        if manifest.messages.iter().all(|m| m.attachments.is_empty()) {
            return Ok(());
        }
        let assets = self.0.assets.clone();
        let thread = thread_id.clone();
        let mut messages = std::mem::take(&mut manifest.messages);
        let (messages, copies) = tokio::task::spawn_blocking(move || {
            let copies = attachment_copies(&mut messages, |attachment| {
                assets.received_attachment(&thread, attachment)
            })?;
            Ok::<_, Trouble>((messages, copies))
        })
        .await
        .map_err(|error| Trouble(error.to_string()))??;
        manifest.messages = messages;
        let Some(copies) = copies else {
            return Ok(());
        };
        // The staging files still exist and the asset store may be on another volume.
        let available = self.0.host.free_bytes(copies.folder).await;
        space_for(available, copies.bytes).map_err(|why| Trouble(why.to_owned()))?;
        let stored: HashMap<&str, &PathBuf> = files
            .iter()
            .filter_map(|(what, path)| match what {
                What::Attachment { id } => Some((id.as_str(), path)),
                _ => None,
            })
            .collect();
        let invalid = || Trouble("The move contains an invalid attachment.".to_owned());
        for original in copies.files {
            let from = *stored.get(id_of(&original)).ok_or_else(invalid)?;
            let taken = self
                .0
                .assets
                .receive(thread_id, original, from.clone())
                .await?
                .ok_or_else(invalid)?;
            made.attachments.push(id_of(&taken).to_owned());
        }
        Ok(())
    }

    fn chat(
        &self,
        manifest: Manifest,
        thread_id: ThreadId,
        workspace: Workspace,
    ) -> Result<MovedChat, Trouble> {
        let groups = self
            .0
            .threads
            .env()
            .settings
            .settings()
            .thread_groups_enabled;
        let command_id = CommandId::new(format!("command:thread-import:{thread_id}"));
        let command_id = command_id.map_err(|error| Trouble(error.to_string()))?;
        let project_id = workspace
            .project_id
            .ok_or_else(|| Trouble("The move has no project.".to_owned()))?;
        Ok(MovedChat {
            continuation: continuation(&manifest),
            create: OrchestrationV2CommandThreadCreate {
                r#type: Default::default(),
                created_by: OrchestrationV2Actor::Agent,
                creation_source: OrchestrationV2CreationSource::Mcp,
                command_id,
                thread_id,
                project_id,
                launched_from: Some(OrchestrationV2ThreadReference {
                    thread_id: manifest.source.thread_id,
                    environment_id: Some(manifest.source.environment_id),
                    title: Some(manifest.title.clone()),
                }),
                title: manifest.title,
                title_renamed: None,
                model_selection: manifest.model_selection,
                runtime_mode: manifest.runtime_mode,
                interaction_mode: manifest.interaction_mode,
                branch: workspace.branch,
                worktree_path: workspace.path,
                review_pull_request: None,
                group: manifest.group.filter(|_| groups),
                delegated_from: None,
                workflow_run: None,
                initial_message: None,
            },
            subagent_branches: manifest
                .work
                .into_iter()
                .flat_map(|work| work.subagents)
                .map(|branch| branch.name)
                .collect(),
            messages: manifest.messages,
        })
    }

    /// From here on a failure can only delay the first turn. Never roll back the checkout.
    async fn go_on(&self, id: &str, thread_id: ThreadId) {
        let started = Instant::now();
        let ids = (
            CommandId::new(format!("command:thread-import:{thread_id}:continue")),
            MessageId::new(format!("{thread_id}:continue")),
        );
        let (Ok(command_id), Ok(message_id)) = ids else {
            return;
        };
        let threads = &self.0.threads;
        let mut delays = [250, 1_000].into_iter();
        loop {
            if self.0.stop.is_cancelled() {
                return;
            }
            match self
                .start_import(&thread_id, &command_id, &message_id)
                .await
            {
                Ok(()) => break,
                Err(error) => {
                    // A lost reply is harmless. An explicit rejection needs a new user command.
                    if matches!(threads.has_accepted(&command_id).await, Ok(true)) {
                        break;
                    }
                    if matches!(threads.has_receipt(&command_id).await, Ok(false))
                        && let Some(ms) = delays.next()
                    {
                        tokio::select! {
                            () = self.0.stop.cancelled() => return,
                            () = tokio::time::sleep(Duration::from_millis(ms)) => continue,
                        }
                    }
                    if self.0.stop.is_cancelled() {
                        return;
                    }
                    let problem = error.0;
                    let thread = thread_id.clone();
                    if let Err(error) = threads
                        .env()
                        .store
                        .transact(move |tx| tx.import_problem(&thread, problem, crate::now()))
                        .await
                    {
                        tracing::warn!(%error, "could not record why the first turn is pending");
                        return;
                    }
                    break;
                }
            }
        }
        tracing::debug!(move_id = id, elapsed = ?started.elapsed(), "processed the first instruction of a move");
        // The metadata and command receipt are authoritative, even if this acknowledgement fails.
        if let Err(error) = self
            .update(
                id,
                "state = 'imported'",
                "state = 'landed', message = NULL",
                Vec::new(),
            )
            .await
        {
            tracing::warn!(%error, "the end of a move could not be written down");
        }
    }

    async fn start_import(
        &self,
        thread_id: &ThreadId,
        command_id: &CommandId,
        message_id: &MessageId,
    ) -> Result<(), Trouble> {
        let threads = &self.0.threads;
        let (thread, command) = (thread_id.clone(), command_id.clone());
        let pending = threads
            .env()
            .store
            .read(move |conn| {
                if reads::receipt(conn, &command)?.is_some_and(|receipt| {
                    receipt.status == vanish_core::model::ReceiptStatus::Accepted
                }) {
                    return Ok(None);
                }
                Ok(reads::thread(conn, &thread)?.and_then(|thread| thread.imported_turn.flatten()))
            })
            .await?;
        let Some(pending) = pending.filter(|pending| pending.problem.is_none()) else {
            return Ok(());
        };
        let target = pending.target.as_deref().ok_or_else(|| {
            Trouble("Check the account and project before continuing this older import.".to_owned())
        })?;
        self.validate(target).await?;
        let message = OrchestrationV2CommandMessageDispatch {
            creation_source: OrchestrationV2CreationSource::Mcp,
            linked_sender: Some(pending.sender),
            ..crate::plain_message(
                thread_id.clone(),
                command_id.clone(),
                message_id.clone(),
                pending.text,
            )
        };
        threads
            .dispatch(OrchestrationV2Command::MessageDispatch(Box::new(message)))
            .await?;
        Ok(())
    }

    /// Stops a move wherever it is. One that has landed stays: the answer says so.
    async fn cancel(&self, id: &str) -> Result<Status, Error> {
        let store = &self.0.threads.env().store;
        loop {
            let landing = {
                let landings = self
                    .0
                    .landings
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                landings.get(id).cloned()
            };
            if let Some(mut landing) = landing {
                landing.cancel.cancel();
                let _ = landing.done.wait_for(|done| *done).await;
            }
            let row_id = id.to_owned();
            // Also when nothing is known of it: an upload still on its way is refused then.
            let status = store
                .transact(move |tx| {
                    tx.conn().execute(
                        "INSERT INTO peer_moves
                           (id, source_environment, source_thread, state, updated_at)
                         VALUES (?1, '', '', 'cancelled', ?2)
                         ON CONFLICT (id) DO UPDATE SET state = 'cancelled', updated_at = ?2
                           WHERE state IN ('received', 'failed')",
                        params![row_id, crate::now().epoch_millis()],
                    )?;
                    Ok(status_of(row(tx.conn(), &row_id)?))
                })
                .await?;
            if status == Status::Cancelled {
                self.forget_files(id).await;
            }
            // Another request may have begun to land it in between.
            if status != Status::Landing || self.0.stop.is_cancelled() {
                return Ok(status);
            }
        }
    }

    /// Peer requests can arrive before the background task runs. Only transfers that can
    /// change a parcel need to wait for this, not discovery or read-only receipt checks.
    pub(super) async fn recover(&self) -> Result<(), Error> {
        if self.0.recovered.get().is_some() {
            return Ok(());
        }
        sweep_once(&self.0.recovered, Box::pin(self.interrupted())).await
    }

    async fn interrupted(&self) -> Result<(PathBuf, HashSet<String>), Error> {
        let store = &self.0.threads.env().store;
        let open = store
            .read(|conn| {
                let mut statement = conn.prepare(
                    "SELECT id, state, thread_id, repo_root, worktree, turn_saved = 0 FROM peer_moves
                     WHERE state IN ('landing', 'imported')",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok(Cut {
                        id: row.get(0)?,
                        imported: row.get::<_, String>(1)? == "imported",
                        thread_id: row.get(2)?,
                        repo_root: row.get(3)?,
                        worktree: row.get(4)?,
                        legacy: row.get(5)?,
                    })
                })?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .await?;
        for cut in open {
            if cut.imported {
                self.finish(&cut).await?;
            } else {
                self.take_back(&cut).await?;
            }
        }
        let now = crate::now().epoch_millis();
        let known = store
            .transact(move |tx| retained_uploads(tx.conn(), now))
            .await?;
        Ok((self.0.host.moves_dir(), known))
    }

    async fn finish(&self, cut: &Cut) -> Result<(), Error> {
        let Some(Ok(thread_id)) = cut.thread_id.clone().map(ThreadId::new) else {
            return Ok(());
        };
        if cut.legacy {
            let path = self.folder(&cut.id).join("manifest.json");
            if let Ok(bytes) = tokio::fs::read(path).await
                && let Ok(manifest) = read_manifest(&bytes)
                && moved_thread_id(&manifest.source, &cut.id).as_ref() == Some(&thread_id)
            {
                let pending = continuation(&manifest);
                let (thread, id) = (thread_id.clone(), cut.id.clone());
                self.0
                    .threads
                    .env()
                    .store
                    .transact(move |tx| {
                        tx.recover_import(&thread, pending, crate::now())?;
                        tx.conn()
                            .execute("UPDATE peer_moves SET turn_saved = 1 WHERE id = ?1", [id])?;
                        Ok(())
                    })
                    .await?;
            }
        }
        self.go_on(&cut.id, thread_id).await;
        self.forget_files(&cut.id).await;
        Ok(())
    }

    async fn take_back(&self, cut: &Cut) -> Result<(), Error> {
        match (&cut.repo_root, &cut.worktree) {
            (Some(root), Some(worktree)) => {
                self.0
                    .git
                    .discard(Path::new(root), Path::new(worktree), &cut.id)
                    .await;
            }
            (None, Some(folder)) => {
                if let Err(error) = tokio::fs::remove_dir_all(folder).await
                    && error.kind() != io::ErrorKind::NotFound
                {
                    tracing::warn!(%error, "could not remove the folder of a move that was cut off");
                }
            }
            _ => {}
        }
        let set = "state = 'received', repo_root = NULL, worktree = NULL";
        self.update(&cut.id, "state = 'landing'", set, Vec::new())
            .await?;
        Ok(())
    }
}

/// Keep the recovery snapshot and its cleanup together. A failed or interrupted recovery
/// leaves the gate closed so the next transfer retries it before writing anything.
async fn sweep_once(
    recovered: &OnceCell<()>,
    interrupted: impl Future<Output = Result<(PathBuf, HashSet<String>), Error>>,
) -> Result<(), Error> {
    recovered
        .get_or_try_init(|| async {
            let (directory, known) = interrupted.await?;
            let mut folders = match tokio::fs::read_dir(directory).await {
                Ok(folders) => folders,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(crate::invalid(error)),
            };
            while let Some(folder) = folders.next_entry().await.map_err(crate::invalid)? {
                let name = folder.file_name();
                let id = name.to_str().and_then(|name| name.strip_prefix("in-"));
                if id.is_some_and(|id| known.contains(id)) {
                    continue;
                }
                if let Err(error) = tokio::fs::remove_dir_all(folder.path()).await {
                    tracing::warn!(%error, "could not remove files left of a move");
                }
            }
            Ok(())
        })
        .await
        .copied()
}

fn continuation(manifest: &Manifest) -> OrchestrationV2ImportedTurn {
    OrchestrationV2ImportedTurn {
        target: manifest.target.clone(),
        sender: OrchestrationV2LinkedSender {
            environment_id: manifest.source.environment_id.clone(),
            thread_id: manifest.source.thread_id.clone(),
            title: manifest.title.clone(),
        },
        text: manifest.continuation.clone(),
        instance_id: manifest.model_selection.instance_id.clone(),
        problem: None,
    }
}

/// A landing that a stop cut off.
struct Cut {
    id: String,
    imported: bool,
    // A previous server stored the instruction only in the upload folder.
    legacy: bool,
    thread_id: Option<String>,
    repo_root: Option<String>,
    worktree: Option<String>,
}

/// Run inside the write transaction. Only acknowledge the exact body that won the race.
/// A landing that already started must still return its ownership receipt to the sender.
fn commit_upload(
    conn: &Connection,
    id: &str,
    source: &Source,
    part: &Path,
    folder: &Path,
    previous: Option<i64>,
    now: i64,
) -> Result<io::Result<Option<Status>>, Error> {
    let receipt = row(conn, id)?;
    let current = receipt.as_ref().map(|row| row.updated_at);
    let status = status_of(receipt);
    if current.is_some() && status != Status::Received {
        return Ok(Ok(Some(status)));
    }
    if current != previous {
        return Ok(Ok(None));
    }
    // Two uploads may finish in one millisecond or across a clock adjustment.
    let stamp = current.map_or(now, |old| now.max(old.saturating_add(1)));
    if let Err(error) = replace(part, folder) {
        return Ok(Err(error));
    }
    conn.execute(
        "INSERT OR REPLACE INTO peer_moves
           (id, source_environment, source_thread, state, updated_at)
         VALUES (?1, ?2, ?3, 'received', ?4)",
        params![
            id,
            source.environment_id.as_str(),
            source.thread_id.as_str(),
            stamp
        ],
    )?;
    Ok(Ok(Some(Status::Received)))
}

fn replace(part: &Path, folder: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    std::fs::rename(part, folder)
}

fn id_of(attachment: &ChatAttachment) -> &str {
    match attachment {
        ChatAttachment::Image(image) => &image.id,
        ChatAttachment::File(file) => &file.id,
        ChatAttachment::Unknown(other) => &other.id,
    }
}

pub(super) fn provider_name(driver: &str) -> &str {
    match driver {
        "claudeAgent" => "Claude",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        "devReplay" => "Replay (dev)",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanish_contracts::ChatFileAttachment;

    #[tokio::test]
    async fn a_transfer_during_restart_keeps_its_parcels() -> Result<(), Box<dyn std::error::Error>>
    {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let recovered = OnceCell::new();
        let failed = || async { Err(crate::invalid("could not read receipts")) };
        assert!(sweep_once(&recovered, failed()).await.is_err());
        // A NUL makes the path invalid on both supported systems, even as root.
        assert!(
            sweep_once(&recovered, async {
                Ok((root.join("bad\0path"), HashSet::new()))
            })
            .await
            .is_err()
        );
        for name in ["part-stale", "out-stale", "in-stale", "in-keep"] {
            std::fs::create_dir(root.join(name))?;
        }

        let (upload, waiting) = tokio::sync::oneshot::channel();
        let restart = sweep_once(&recovered, async {
            waiting.await.map_err(crate::invalid)?;
            Ok((root.to_owned(), HashSet::from(["keep".to_owned()])))
        });
        let transfer = async {
            let _ = upload.send(());
            sweep_once(&recovered, failed()).await?;
            for name in ["part-new", "in-new", "out-new"] {
                std::fs::create_dir(root.join(name)).map_err(crate::invalid)?;
            }
            Ok::<(), Error>(())
        };
        let (cleaned, started) = tokio::join!(biased; restart, transfer);
        cleaned?;
        started?;
        sweep_once(&recovered, failed()).await?;
        for name in ["part-stale", "out-stale", "in-stale"] {
            assert!(!root.join(name).exists(), "{name}");
        }
        for name in ["in-keep", "part-new", "in-new", "out-new"] {
            assert!(root.join(name).is_dir(), "{name}");
        }
        Ok(())
    }

    #[test]
    fn late_uploads_cannot_replace_or_acknowledge_another_body()
    -> Result<(), Box<dyn std::error::Error>> {
        let conn = Connection::open_in_memory()?;
        for step in crate::SCHEMA.steps {
            conn.execute_batch(step)?;
        }
        let source = Source {
            environment_id: EnvironmentId::new("desk").map_err(crate::invalid)?,
            label: "Desk".to_owned(),
            thread_id: ThreadId::new("thread-one").map_err(crate::invalid)?,
        };
        let directory = tempfile::tempdir()?;
        let folder = directory.path().join("in-move");
        let upload = |name: &str, previous, now| -> Result<_, Box<dyn std::error::Error>> {
            let part = directory.path().join(name);
            std::fs::create_dir(&part)?;
            std::fs::write(part.join("manifest.json"), name)?;
            Ok(commit_upload(
                &conn, "move", &source, &part, &folder, previous, now,
            )??)
        };
        assert_eq!(upload("first", None, 100)?, Some(Status::Received));
        assert_eq!(upload("late", None, 101)?, None);
        assert_eq!(upload("retry", Some(100), 100)?, Some(Status::Received));
        assert_eq!(upload("stale", Some(100), 102)?, None);
        assert_eq!(upload("latest", Some(101), 50)?, Some(Status::Received));
        assert_eq!(upload("older", Some(101), 103)?, None);
        assert_eq!(row(&conn, "move")?.map(|row| row.updated_at), Some(102));
        conn.execute("UPDATE peer_moves SET state = 'landing'", [])?;
        assert_eq!(
            upload("while landing", Some(101), 104)?,
            Some(Status::Landing)
        );
        conn.execute(
            "UPDATE peer_moves SET state = 'imported', thread_id = 'there'",
            [],
        )?;
        assert!(matches!(
            upload("after commit", Some(102), 105)?,
            Some(Status::Landed { thread_id }) if thread_id.as_str() == "there"
        ));
        assert_eq!(
            std::fs::read_to_string(folder.join("manifest.json"))?,
            "latest"
        );
        Ok(())
    }

    #[test]
    fn upload_leaves_space_for_the_receipt_and_refuses_unknown_capacity() {
        assert!(space_for(None, 0).is_err());
        assert!(space_for(Some(1), u64::MAX).is_err());
        assert!(space_for(Some(MOVE_RESERVE + 9), 10).is_err());
        assert!(space_for(Some(MOVE_RESERVE + 10), 10).is_ok());
    }

    #[test]
    fn shared_attachments_require_one_matching_part() -> Result<(), String> {
        let part = |id: &str, size| Entry {
            what: What::Attachment { id: id.to_owned() },
            size,
        };
        let message = MovedMessage {
            from_user: true,
            text: String::new(),
            created_at: Default::default(),
            attachments: vec![ChatAttachment::File(ChatFileAttachment {
                id: "file".to_owned(),
                name: "work.txt".to_owned(),
                mime_type: "text/plain".to_owned(),
                size_bytes: 10,
                source: None,
            })],
        };
        let mut messages = [message.clone(), message];
        assert!(attachments_match(&[part("file", 10)], &messages));
        assert!(!attachments_match(&[part("other", 10)], &messages));
        assert!(!attachments_match(&[part("file", 11)], &messages));
        assert!(!attachments_match(
            &[part("file", 10), part("file", 10)],
            &messages
        ));
        assert!(!attachments_match(
            &[part("file", 10), part("unused", 1)],
            &messages
        ));
        assert!(!attachments_match(&[], &messages));
        let copies = attachment_copies(&mut messages, |source| {
            let ChatAttachment::File(mut file) = source.clone() else {
                return None;
            };
            file.id = "local".to_owned();
            Some((
                ChatAttachment::File(file),
                PathBuf::from("assets/local.txt"),
            ))
        })
        .map_err(|why| why.0)?
        .ok_or("no copies")?;
        assert_eq!(copies.folder, Path::new("assets"));
        assert_eq!(copies.files.len(), 1);
        assert_eq!(copies.bytes, 10);
        assert!(space_for(Some(MOVE_RESERVE + 9), copies.bytes).is_err());
        assert!(space_for(Some(MOVE_RESERVE + 10), copies.bytes).is_ok());
        assert!(
            messages
                .iter()
                .all(|message| id_of(&message.attachments[0]) == "local")
        );
        Ok(())
    }

    #[test]
    fn expired_uploads_leave_a_failure_receipt_and_landed_chats_keep_theirs() -> Result<(), Error> {
        let conn = Connection::open_in_memory()?;
        for step in crate::SCHEMA.steps {
            conn.execute_batch(step)?;
        }
        let now = 2 * ABANDONED;
        conn.execute(
            "INSERT INTO peer_moves (id, source_environment, source_thread, state, thread_id, updated_at)
             VALUES ('old', 'a', 'one', 'received', NULL, ?1),
                    ('new', 'a', 'two', 'received', NULL, ?2),
                    ('done', 'a', 'three', 'landed', 'arrived', ?1)",
            params![now - ABANDONED - 1, now - ABANDONED],
        )?;
        assert_eq!(
            retained_uploads(&conn, now)?,
            HashSet::from(["new".to_owned()])
        );
        assert_eq!(status_of(row(&conn, "new")?), Status::Received);
        assert!(retained_uploads(&conn, now + 1)?.is_empty());
        assert!(
            matches!(status_of(row(&conn, "old")?), Status::Failed { message }
            if message.contains("expired"))
        );
        assert!(
            matches!(status_of(row(&conn, "done")?), Status::Landed { thread_id }
            if thread_id.as_str() == "arrived")
        );
        Ok(())
    }
}
