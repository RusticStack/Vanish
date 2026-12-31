//! The computer a chat leaves: it packs the chat, sends it and asks the other one to land it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::Method;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;
use vanish_assets::Assets;
use vanish_contracts::{
    EnvironmentId, OrchestrationV2AppThread, OrchestrationV2ThreadHandoffDeparting as Departing,
    OrchestrationV2ThreadHandoffStep as Step, ThreadId,
};
use vanish_core::model::{Error, ProjectRecord};
use vanish_core::store::moved::{cut, readiness, subagent_work};
use vanish_core::store::reads;
use vanish_core::threads::Threads;
use vanish_git::moves::{Capture, ExtraWork, MoveError, MoveGit, PackInput, Package};
use vanish_workspace::lease::Lease;

use super::history::{
    Attachments, Conversation, History, MAX_SUBAGENTS, conversation_with, moved_branch,
    subagent_reports,
};
use super::{
    Branch, CHECK, Entry, GitWork, HOLD_SECONDS, MAX_FILES, Manifest, Ownership, PATH, Prospect,
    Question, Source, Status, What, moved_thread_id, preview, scratch, targets,
};
use crate::http::{Address, CallError, Piece, UploadProgress, call, upload};
use crate::{Computer, Directory, Host};

const CONTINUE: &str = "This thread was just moved here from another machine, with its conversation and its uncommitted work. Continue where it left off.";
const LFS: &str = "Tell the user the files are still pointers. Download only from an LFS endpoint already trusted on this machine. If the endpoint is unverified, ask the user to approve it first. A moved .lfsconfig is not a trusted source.";
/// In UTF-16 units.
const MAX_CONTINUATION: usize = 120_000;
const FIRST_WAIT: Duration = Duration::from_secs(2);
const LONGEST_WAIT: Duration = Duration::from_secs(300);

/// Why a move does not go on.
#[derive(Debug)]
pub(super) enum Halt {
    /// The text is for the user.
    Failed(String),
    /// A safety check prevented packing. Do not start a new turn to report this.
    Blocked(String),
    Cancelled,
    /// This server ends. The move goes on after the next start.
    Stopped,
}

impl From<Error> for Halt {
    fn from(error: Error) -> Self {
        tracing::warn!(%error, "a chat could not be packed");
        Self::Failed("The conversation could not be read.".to_owned())
    }
}

impl From<MoveError> for Halt {
    fn from(error: MoveError) -> Self {
        match error {
            MoveError::Cancelled => Self::Cancelled,
            MoveError::Changed => Self::Blocked(error.to_string()),
            error => Self::Failed(error.to_string()),
        }
    }
}

/// Where a move writes what it is doing.
pub(super) trait Log: Send + Sync {
    fn step(&self, step: Step) -> impl Future<Output = ()> + Send;
    /// From here on the other computer may have the chat.
    fn confirming(&self) -> impl Future<Output = Result<(), Error>> + Send;
    fn cancelling(&self) -> impl Future<Output = Result<(), Error>> + Send;
    fn pending(&self);
    fn check_again(&self) -> impl Future<Output = ()> + Send;
}

pub(super) struct Departures {
    pub(super) here: EnvironmentId,
    pub(super) host: Arc<dyn Host>,
    pub(super) threads: Threads,
    pub(super) assets: Assets,
    pub(super) directory: Directory,
    pub(super) git: MoveGit,
    /// All outgoing packs write to the same moves directory on this computer.
    pub(super) packing: tokio::sync::Mutex<()>,
    pub(super) tasks: TaskTracker,
    pub(super) stop: CancellationToken,
}

enum Snapshot {
    Git(Capture),
    Folder(scratch::Snapshot),
}

/// Everything a move sends.
struct Parcel {
    pieces: Vec<Piece>,
    attachments: Option<Attachments>,
    /// The files made for it, removed with it.
    folder: PathBuf,
    tasks: TaskTracker,
}

fn path(move_id: &str) -> String {
    format!("{PATH}{move_id}")
}

pub(super) fn silent(label: &str) -> String {
    format!("{label} is not answering right now.")
}

fn failed(label: &str, error: &CallError) -> Halt {
    Halt::Failed(match error {
        CallError::Refused { message, .. } => message.clone(),
        CallError::Off(_) => silent(label),
        CallError::Unreachable(_) => format!("{label} stopped answering."),
    })
}

/// Asks whether such a chat can come there.
pub(super) async fn ask(address: &Address, question: &Question) -> Result<Prospect, CallError> {
    let within = Duration::from_secs(20);
    call(
        address,
        Method::POST,
        &format!("{PATH}{CHECK}"),
        Some(question),
        within,
    )
    .await
}

/// Tells the other computer to forget a move, and hears whether it has landed already.
async fn take_back(address: &Address, move_id: &str) -> Result<Status, CallError> {
    let within = Duration::from_secs(60);
    call(address, Method::DELETE, &path(move_id), None::<&()>, within).await
}

/// After a landing request, only a durable outcome on the other computer can unlock a copy.
#[derive(Debug)]
enum Answer {
    Settled(Result<ThreadId, Halt>),
    Arriving { held: bool },
    Waiting,
}

fn resolve(
    answer: Result<Status, CallError>,
    expected: &ThreadId,
    cancelling: bool,
    label: &str,
    elapsed: Duration,
) -> Answer {
    match answer {
        Ok(Status::Landed { thread_id }) if thread_id == *expected => {
            Answer::Settled(Ok(thread_id))
        }
        Ok(Status::Cancelled | Status::Failed { .. }) if cancelling => {
            Answer::Settled(Err(Halt::Cancelled))
        }
        Ok(Status::Cancelled) => Answer::Settled(Err(Halt::Failed(format!(
            "The move was stopped on {label}."
        )))),
        Ok(Status::Failed { message }) => Answer::Settled(Err(Halt::Failed(message))),
        Ok(Status::Received | Status::Landing) if !cancelling => Answer::Arriving {
            held: elapsed >= Duration::from_secs(HOLD_SECONDS),
        },
        Ok(_) => Answer::Waiting,
        Err(error) => {
            tracing::info!(%error, "waiting for the other computer to confirm a move");
            Answer::Waiting
        }
    }
}

impl Departures {
    /// Whether a cancel came, or else this server ends.
    fn halted(&self) -> Halt {
        if self.stop.is_cancelled() {
            Halt::Stopped
        } else {
            Halt::Cancelled
        }
    }

    async fn address(&self, environment: &EnvironmentId) -> Result<Option<Address>, Error> {
        let computer = self.directory.find(environment).await?;
        Ok(computer.and_then(|Computer { address, .. }| address))
    }

    /// Brings the chat to the other computer; returns its id there. `cancel` also ends with the
    /// server.
    pub(super) async fn run(
        &self,
        thread: &OrchestrationV2AppThread,
        handoff: &Departing,
        cancel: &CancellationToken,
        log: &impl Log,
    ) -> Result<ThreadId, Halt> {
        // Once the other computer was asked to land it, only its answer tells what became of it.
        if handoff.confirming_import.is_none() {
            if cancel.is_cancelled() {
                return Err(self.halted());
            }
            let sent = self.hand_over(thread, handoff, cancel, log).await;
            if let Err(halt) = sent {
                if cancel.is_cancelled() && !self.stop.is_cancelled() {
                    log.cancelling().await?;
                }
                if !matches!(halt, Halt::Stopped | Halt::Blocked(_)) {
                    self.forget_there(handoff).await;
                }
                return Err(if cancel.is_cancelled() {
                    self.halted()
                } else {
                    halt
                });
            }
            log.confirming().await?;
            // Release the writer lease before retiring the private snapshot.
            drop(sent);
        }
        let check = Ownership {
            destination: handoff.environment_id.clone(),
            source: self.source(&thread.id),
        };
        let Some(expected) = moved_thread_id(&check.source, &handoff.handoff_id) else {
            return Err(Halt::Stopped);
        };
        let mut cancelling = handoff.cancel_requested.is_some();
        let mut offers = self.directory.offers_changed();
        let mut wait = FIRST_WAIT;
        loop {
            let started = Instant::now();
            let answer = tokio::select! {
                biased;
                () = self.stop.cancelled() => return Err(Halt::Stopped),
                () = cancel.cancelled(), if !cancelling => {
                    if let Err(error) = log.cancelling().await {
                        tracing::error!(%error, "could not record the cancellation of a move");
                        return Err(Halt::Stopped);
                    }
                    cancelling = true;
                    wait = FIRST_WAIT;
                    continue;
                }
                answer = self.confirm(handoff, &check, cancelling) => answer,
            };
            match resolve(
                answer,
                &expected,
                cancelling,
                &handoff.label,
                started.elapsed(),
            ) {
                Answer::Settled(outcome) => return outcome,
                Answer::Arriving { held } => {
                    log.step(Step::Arriving).await;
                    if held {
                        wait = FIRST_WAIT;
                        continue;
                    }
                }
                Answer::Waiting => log.step(Step::Waiting).await,
            }
            if cancelling {
                log.pending();
            }
            tokio::select! {
                () = self.stop.cancelled() => return Err(Halt::Stopped),
                () = cancel.cancelled(), if !cancelling => {}
                () = log.check_again() => wait = FIRST_WAIT,
                _ = offers.changed() => wait = FIRST_WAIT,
                () = tokio::time::sleep(wait) => wait = (wait * 2).min(LONGEST_WAIT),
            }
        }
    }

    fn source(&self, thread: &ThreadId) -> Source {
        Source {
            environment_id: self.here.clone(),
            label: self.host.label(),
            thread_id: thread.clone(),
        }
    }

    async fn confirm(
        &self,
        handoff: &Departing,
        check: &Ownership,
        cancelling: bool,
    ) -> Result<Status, CallError> {
        let unreachable = |error: Error| CallError::Unreachable(Box::new(error));
        let address = self
            .address(&handoff.environment_id)
            .await
            .map_err(unreachable)?;
        let Some(address) = address else {
            return Err(CallError::Off("it is not online".into()));
        };
        let within = Duration::from_secs(HOLD_SECONDS + 20);
        let path = path(&handoff.handoff_id);
        if !cancelling {
            let status = call(
                &address,
                Method::POST,
                &format!("{path}/land"),
                None::<&()>,
                within,
            )
            .await?;
            if status != Status::Unknown {
                return Ok(status);
            }
        }
        // Never send another landing request after a cancellation, even on an older peer.
        let status = call(
            &address,
            Method::POST,
            &format!("{path}/status"),
            Some(check),
            within,
        )
        .await?;
        if cancelling && matches!(status, Status::Unknown | Status::Received | Status::Landing) {
            return call(
                &address,
                Method::POST,
                &format!("{path}/withdraw"),
                Some(check),
                within,
            )
            .await;
        }
        Ok(status)
    }

    /// Best effort: files nobody asks to land are removed there after a day.
    async fn forget_there(&self, handoff: &Departing) {
        if let Ok(Some(address)) = self.address(&handoff.environment_id).await
            && let Err(error) = take_back(&address, &handoff.handoff_id).await
        {
            tracing::debug!(%error, "the other computer keeps the files of a move for a day");
        }
    }

    async fn hand_over(
        &self,
        thread: &OrchestrationV2AppThread,
        handoff: &Departing,
        cancel: &CancellationToken,
        log: &impl Log,
    ) -> Result<(Lease, Parcel), Halt> {
        let Some(target) = handoff.target.as_deref() else {
            return Err(Halt::Failed(targets::UPDATE.to_owned()));
        };
        let mut offers = self.directory.offers_changed();
        let mut wait = FIRST_WAIT;
        let (address, checkout) = loop {
            if let Some(address) = self.address(&handoff.environment_id).await? {
                let checkout = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(self.halted()),
                    slot = self.host.reserve_checkout() => slot,
                };
                let mut question = Question::for_thread(&*self.host, thread)
                    .map_err(|why| Halt::Failed(why.to_owned()))?;
                question.project_id = handoff.project_id.clone();
                if handoff.project_id.is_some() {
                    question.repository = self.repository(thread).await?;
                } else if !self.host.is_scratch_project(&thread.project_id).await {
                    return Err(Halt::Failed(targets::CHANGED.to_owned()));
                }
                if target.environment_id != handoff.environment_id || !question.accepts(target) {
                    return Err(Halt::Failed(targets::CHANGED.to_owned()));
                }
                let prospect = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(self.halted()),
                    prospect = ask(&address, &question) => prospect,
                };
                match prospect {
                    Ok(prospect) => {
                        prospect.verify(target).map_err(Halt::Failed)?;
                        break (address, checkout);
                    }
                    Err(CallError::Off(_) | CallError::Unreachable(_))
                        if handoff.boundary.is_some() => {}
                    Err(error) => return Err(failed(&handoff.label, &error)),
                }
            } else if handoff.boundary.is_none() {
                return Err(Halt::Failed(silent(&handoff.label)));
            }
            // An SSH route may have gone away during the turn. No checkout or parcel is held.
            log.step(Step::Waiting).await;
            tokio::select! {
                () = cancel.cancelled() => return Err(self.halted()),
                _ = offers.changed() => wait = FIRST_WAIT,
                () = tokio::time::sleep(wait) => wait = (wait * 2).min(LONGEST_WAIT),
            }
        };
        let packing = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(self.halted()),
            packing = self.packing.lock() => packing,
        };
        // The source is already read-only. Recheck after any wait, including a restart, as
        // close to packing as possible. Never use a local probe to undo a possible import.
        if !self.host.can_move(&thread.id).await {
            return Err(Halt::Blocked("The agent still has work here or could not confirm it was idle. Check its background work before trying again.".to_owned()));
        }
        let id = thread.id.clone();
        let ready = self
            .threads
            .env()
            .store
            .read(move |conn| readiness(conn, &id))
            .await?;
        if !ready
            .depart(None)
            .map_err(|why| Halt::Blocked(why.to_owned()))?
            || handoff
                .boundary
                .as_deref()
                .is_some_and(|accepted| Some(accepted) != ready.boundary.as_ref())
        {
            return Err(Halt::Blocked(
                "The thread changed while waiting to move. Check it before trying again."
                    .to_owned(),
            ));
        }

        let root = self.host.moves_dir();
        let folder = root.join(format!("out-{}", Uuid::new_v4().simple()));
        let made = async {
            tokio::fs::create_dir_all(&root).await?;
            tokio::fs::create_dir(&folder).await
        }
        .await;
        made.map_err(|_| Halt::Failed("No temp space for the move.".to_owned()))?;
        let parcel = Parcel {
            pieces: Vec::new(),
            attachments: None,
            folder,
            tasks: self.tasks.clone(),
        };
        // Both halves end by themselves on a cancel; a pack that is dropped would leave its refs.
        let sent = async {
            log.step(Step::Packing).await;
            let started = Instant::now();
            let packed = self
                .pack(thread, handoff, ready.instruction_revision, parcel, cancel)
                .await;
            tracing::debug!(
                move_id = %handoff.handoff_id,
                elapsed = ?started.elapsed(),
                complete = packed.is_ok(),
                "move packing ended"
            );
            let (mut parcel, mut lease, snapshot) = packed?;
            drop(checkout);
            drop(packing);
            if cancel.is_cancelled() {
                return Err(self.halted());
            }
            log.step(Step::Sending).await;
            let path = path(&handoff.handoff_id);
            let pieces = std::mem::take(&mut parcel.pieces);
            let mut progress = UploadProgress::default();
            let started = Instant::now();
            let sent = tokio::select! {
                sent = upload::<Status>(&address, &path, pieces, &mut progress) => Some(sent),
                () = cancel.cancelled() => None,
            };
            tracing::debug!(
                move_id = %handoff.handoff_id,
                elapsed = ?started.elapsed(),
                body_bytes = progress.body_bytes,
                queued_bytes = progress.queued_bytes,
                first_queued = ?progress.first_queued,
                received = matches!(sent, Some(Ok(Status::Received))),
                "move upload ended"
            );
            let sent = sent.ok_or_else(|| self.halted())?;
            match sent {
                Ok(Status::Received) => {
                    let checked = self
                        .revalidate(
                            thread,
                            target.repository.as_deref(),
                            snapshot,
                            parcel.attachments.take(),
                            &mut lease,
                            cancel,
                        )
                        .await;
                    if cancel.is_cancelled() {
                        return Err(self.halted());
                    }
                    if let Err(reason) = checked {
                        drop(lease);
                        self.forget_there(handoff).await;
                        return Err(Halt::Blocked(reason));
                    }
                    Ok((lease, parcel))
                }
                // A repeated request can return a later state. Only the destination
                // can settle ownership once it may have started landing the chat.
                Ok(_) => Ok((lease, parcel)),
                Err(error) => {
                    tracing::warn!(?error, "a chat could not be sent to another computer");
                    Err(failed(&handoff.label, &error))
                }
            }
        };
        sent.await
    }

    async fn revalidate(
        &self,
        thread: &OrchestrationV2AppThread,
        expected_repository: Option<&str>,
        snapshot: Snapshot,
        attachments: Option<Attachments>,
        lease: &mut Lease,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        // Hashing attachments can take a while. Check the editable checkout last.
        if let Some(files) = attachments {
            let cancel = cancel.clone();
            tokio::task::spawn_blocking(move || files.verify(&cancel))
                .await
                .map_err(|error| error.to_string())??;
        }
        if !lease.try_block_saves() {
            return Err(
                "A file is being saved. Wait for it to finish, then move again.".to_owned(),
            );
        }
        match snapshot {
            Snapshot::Git(capture) => {
                self.git
                    .revalidate(&capture, cancel)
                    .await
                    .map_err(|error| error.to_string())?;
                // Git's checkout fingerprint does not cover the choice of primary remote.
                let current = self
                    .repository(thread)
                    .await
                    .map_err(|error| error.to_string())?;
                if current.is_none() || current.as_deref() != expected_repository {
                    return Err("The source repository changed or is no longer available. Review the move again.".to_owned());
                }
                Ok(())
            }
            Snapshot::Folder(folder) => {
                let cancel = cancel.clone();
                tokio::task::spawn_blocking(move || folder.verify(&cancel))
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|result| result)
            }
        }
    }

    pub(super) async fn repository(
        &self,
        thread: &OrchestrationV2AppThread,
    ) -> Result<Option<String>, Error> {
        let project_id = thread.project_id.clone();
        let project = self
            .threads
            .env()
            .store
            .read(move |conn| reads::project(conn, &project_id))
            .await?;
        let Some(project) = project.filter(|project| project.deleted_at.is_none()) else {
            return Ok(None);
        };
        let repository = self.host.repository(project.workspace_root.clone()).await;
        if let Some(tree) = &thread.worktree_path
            && tree != &project.workspace_root
            && self.host.repository(tree.clone()).await != repository
        {
            return Ok(None);
        }
        Ok(repository)
    }

    async fn pack(
        &self,
        thread: &OrchestrationV2AppThread,
        handoff: &Departing,
        instruction_revision: i64,
        mut parcel: Parcel,
        cancel: &CancellationToken,
    ) -> Result<(Parcel, Lease, Snapshot), Halt> {
        let store = &self.threads.env().store;
        let project_id = thread.project_id.clone();
        let id = thread.id.clone();
        let (project, (listed, unlisted), history, elapsed) = store
            .read(move |conn| {
                let started = Instant::now();
                let project = reads::project(conn, &project_id)?;
                let children = subagent_work(conn, &id, MAX_SUBAGENTS)?;
                let history = History::read(conn, &id)?;
                Ok((project, children, history, started.elapsed()))
            })
            .await?;
        tracing::debug!(move_id = %handoff.handoff_id, ?elapsed, "read a move snapshot");
        let project = project.filter(|project| project.deleted_at.is_none());

        let mut files: Vec<(Entry, Option<PathBuf>)> = Vec::new();
        let lease;
        let snapshot;
        let extras;
        let text;
        let work = if handoff.project_id.is_some() {
            let cwd = thread
                .worktree_path
                .clone()
                .or_else(|| {
                    project
                        .as_ref()
                        .map(|project| project.workspace_root.clone())
                })
                .ok_or_else(|| {
                    Halt::Failed("The checkout for this move is unavailable.".to_owned())
                })?;
            let mut extra_work: Vec<ExtraWork> = thread
                .moved_subagent_branches
                .iter()
                .flatten()
                .map(|branch| ExtraWork {
                    branch: branch.clone(),
                    cwd: None,
                })
                .collect();
            let mut checkouts: Vec<&str> = Vec::new();
            for chat in listed.iter().filter_map(|work| work.chat.as_ref()) {
                let Some(worktree) = chat.worktree_path.as_deref() else {
                    continue;
                };
                if worktree == cwd || checkouts.contains(&worktree) {
                    continue;
                }
                let from = chat.branch.as_deref();
                extra_work.push(ExtraWork {
                    branch: moved_branch(&handoff.handoff_id, checkouts.len(), from),
                    cwd: Some(PathBuf::from(worktree)),
                });
                checkouts.push(worktree);
            }
            let packed = self.bundle(
                thread,
                project.as_ref(),
                &cwd,
                handoff,
                extra_work,
                &parcel.folder,
            );
            let packed = packed.await?;
            let mut roots = vec![cwd.clone()];
            roots.extend(checkouts.into_iter().map(str::to_owned));
            roots.extend(
                packed
                    .tracked_folders
                    .iter()
                    .map(|folder| folder.path.to_string_lossy().into_owned()),
            );
            lease = self.host.snapshot(roots).await.map_err(Halt::Blocked)?;
            let input = self.git.pack(packed, cancel).await;
            if self.stop.is_cancelled() {
                return Err(Halt::Stopped);
            }
            let mut packed = input?;
            preview::check(
                &cwd,
                &mut packed.capture.files.untracked,
                instruction_revision,
                handoff.preview_revision.as_deref(),
            )?;
            let entry = Entry {
                what: What::Bundle,
                size: packed.bundle_bytes,
            };
            files.push((entry, Some(packed.bundle_path.clone())));
            extras = packed.extras.clone();
            text = continuation(handoff.continuation_prompt.as_deref(), Some(&packed));
            let (work, captured) = work_of(packed);
            snapshot = Snapshot::Git(captured);
            Some(work)
        } else {
            let root = project
                .ok_or_else(|| Halt::Failed("The No project folder is unavailable.".to_owned()))?
                .workspace_root;
            let cwd = thread
                .worktree_path
                .as_deref()
                .ok_or_else(|| Halt::Blocked("The No project folder is unavailable.".to_owned()))?;
            lease = self
                .host
                .snapshot(vec![cwd.to_owned()])
                .await
                .map_err(Halt::Blocked)?;
            let folder = PathBuf::from(cwd);
            let out = parcel.folder.clone();
            let cancel = cancel.clone();
            let copied = tokio::task::spawn_blocking(move || {
                scratch::Snapshot::take(PathBuf::from(root), folder, &out, &cancel)
            })
            .await
            .map_err(|error| Halt::Blocked(error.to_string()))?
            .map_err(Halt::Blocked)?;
            preview::check(
                cwd,
                &mut preview::scratch_files(copied.files()).untracked,
                instruction_revision,
                handoff.preview_revision.as_deref(),
            )?;
            for (index, found) in copied.files().iter().enumerate() {
                let is_file = matches!(found.what, What::File { .. });
                let entry = Entry {
                    what: found.what.clone(),
                    size: found.size,
                };
                files.push((
                    entry,
                    is_file.then(|| parcel.folder.join(index.to_string())),
                ));
            }
            extras = Vec::new();
            text = continuation(handoff.continuation_prompt.as_deref(), None);
            snapshot = Snapshot::Folder(copied);
            None
        };
        let assets = self.assets.clone();
        let slots = MAX_FILES.saturating_sub(files.len());
        let cancelled = cancel.clone();
        let Conversation {
            messages,
            attachments,
        } = tokio::task::spawn_blocking(move || {
            let reports = subagent_reports(&listed, unlisted, &extras);
            conversation_with(
                history,
                |id| assets.attachment_path(id).map(PathBuf::from),
                reports,
                crate::now(),
                slots,
                &cancelled,
            )
        })
        .await
        .map_err(|error| Halt::Blocked(error.to_string()))?
        .map_err(Halt::Blocked)?;
        if !attachments.is_empty() {
            let free = self.host.free_bytes(parcel.folder.clone()).await;
            let folder = parcel.folder.join("attachments");
            let out = folder.clone();
            let cancel = cancel.clone();
            let attachments = tokio::task::spawn_blocking(move || {
                Attachments::take(attachments, &out, free, &cancel)
            })
            .await
            .map_err(|error| Halt::Blocked(error.to_string()))?
            .map_err(Halt::Blocked)?;
            for (index, carried) in attachments.files.iter().enumerate() {
                let entry = Entry {
                    what: carried.what.clone(),
                    size: carried.size,
                };
                files.push((entry, Some(folder.join(index.to_string()))));
            }
            parcel.attachments = Some(attachments);
        }

        let target = handoff
            .target
            .as_deref()
            .ok_or_else(|| Halt::Failed(targets::UPDATE.to_owned()))?;
        let mut model_selection = thread.model_selection.clone();
        model_selection.instance_id = target.instance_id.clone();
        let manifest = Manifest {
            source: self.source(&thread.id),
            project_id: handoff.project_id.clone(),
            title: thread.title.clone(),
            target: handoff.target.clone(),
            model_selection,
            runtime_mode: thread.runtime_mode,
            interaction_mode: thread.interaction_mode,
            group: thread.group.clone().flatten(),
            messages,
            continuation: text,
            work,
            files: files.iter().map(|(entry, _)| entry.clone()).collect(),
        };
        let manifest =
            serde_json::to_vec(&manifest).map_err(|error| Halt::Failed(error.to_string()))?;
        let size = u32::try_from(manifest.len())
            .map_err(|_| Halt::Failed("The conversation is too long to move.".to_owned()))?;
        parcel
            .pieces
            .push(Piece::Bytes(Bytes::copy_from_slice(&size.to_be_bytes())));
        parcel.pieces.push(Piece::Bytes(manifest.into()));
        for (Entry { size, .. }, path) in files {
            if let Some(path) = path {
                parcel.pieces.push(Piece::File { path, size });
            }
        }
        Ok((parcel, lease, snapshot))
    }

    async fn bundle(
        &self,
        thread: &OrchestrationV2AppThread,
        project: Option<&ProjectRecord>,
        cwd: &str,
        handoff: &Departing,
        extras: Vec<ExtraWork>,
        out_dir: &Path,
    ) -> Result<PackInput, Halt> {
        let tracked_folders = match project {
            Some(project) => {
                let worktree = thread.worktree_path.as_deref();
                let others = self.host.other_repositories(project, worktree).await;
                others.map_err(Halt::Failed)?
            }
            None => Vec::new(),
        };
        Ok(PackInput {
            cwd: PathBuf::from(cwd),
            move_id: handoff.handoff_id.clone(),
            out_dir: out_dir.to_path_buf(),
            tracked_folders,
            extras,
        })
    }
}

fn work_of(package: Package) -> (GitWork, Capture) {
    let work = GitWork {
        branch: package.branch,
        tip: package.tip,
        snapshot: package.snapshot,
        subagents: package
            .extras
            .into_iter()
            .filter_map(|extra| {
                Some(Branch {
                    name: extra.branch,
                    commit: extra.commit?,
                })
            })
            .collect(),
    };
    (work, package.capture)
}

/// What the agent there starts with.
fn continuation(asked: Option<&str>, package: Option<&Package>) -> String {
    let lfs = match package {
        Some(package) if package.lfs => {
            format!(" Git LFS files in this checkout arrived as pointers. {LFS}")
        }
        Some(package)
            if package
                .extras
                .iter()
                .any(|extra| extra.commit.is_some() && extra.lfs) =>
        {
            format!(" Some moved subagent branches contain Git LFS pointers. {LFS}")
        }
        _ => String::new(),
    };
    let text = cut(asked.unwrap_or(CONTINUE), MAX_CONTINUATION - lfs.len());
    format!("{text}{lfs}")
}

impl Drop for Parcel {
    fn drop(&mut self) {
        super::retire(&self.tasks, std::mem::take(&mut self.folder));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::io;

    #[tokio::test]
    async fn dropping_the_parcel_leaves_deletion_to_a_tracked_task() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let folder = directory.path().join("out");
        let files = folder.join("attachments");
        std::fs::create_dir_all(&files)?;
        std::fs::write(files.join("0"), b"keep")?;
        let tasks = TaskTracker::new();
        drop(Parcel {
            pieces: Vec::new(),
            attachments: None,
            folder: folder.clone(),
            tasks: tasks.clone(),
        });
        // On this single-thread runtime the background task cannot run until the first await.
        assert_eq!(std::fs::read(files.join("0"))?, b"keep");
        tasks.close();
        tasks.wait().await;
        assert!(!folder.exists());
        Ok(())
    }

    #[test]
    fn only_a_definitive_receipt_ends_confirmation() {
        let expected = ThreadId::new("thread-one").unwrap();
        let wrong = ThreadId::new("thread-another").unwrap();
        for cancelling in [false, true] {
            for answer in [
                Ok(Status::Unknown),
                Ok(Status::Landed {
                    thread_id: wrong.clone(),
                }),
                Err(CallError::Off("offline".into())),
                Err(CallError::Unreachable("lost".into())),
                // A server too old for the status question.
                Err(CallError::Refused {
                    status: http::StatusCode::NOT_FOUND,
                    message: String::new(),
                }),
                Err(CallError::Refused {
                    status: http::StatusCode::SERVICE_UNAVAILABLE,
                    message: String::new(),
                }),
            ] {
                assert!(matches!(
                    resolve(answer, &expected, cancelling, "Laptop", Duration::ZERO),
                    Answer::Waiting
                ));
            }
            let arrived = Status::Landed {
                thread_id: expected.clone(),
            };
            assert!(
                matches!(resolve(Ok(arrived), &expected, cancelling, "Laptop", Duration::ZERO), Answer::Settled(Ok(id)) if id == expected)
            );
        }
        for step in [Status::Received, Status::Landing] {
            assert!(matches!(
                resolve(Ok(step.clone()), &expected, false, "Laptop", Duration::ZERO),
                Answer::Arriving { held: false }
            ));
            assert!(matches!(
                resolve(
                    Ok(step.clone()),
                    &expected,
                    false,
                    "Laptop",
                    Duration::from_secs(HOLD_SECONDS)
                ),
                Answer::Arriving { held: true }
            ));
            assert!(matches!(
                resolve(Ok(step), &expected, true, "Laptop", Duration::ZERO),
                Answer::Waiting
            ));
        }
        for stopped in [
            Status::Cancelled,
            Status::Failed {
                message: "no room".into(),
            },
        ] {
            assert!(matches!(
                resolve(Ok(stopped), &expected, true, "Laptop", Duration::ZERO),
                Answer::Settled(Err(Halt::Cancelled))
            ));
        }
    }
}
