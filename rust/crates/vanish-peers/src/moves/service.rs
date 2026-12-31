//! What a person and an agent can do about moving a chat, and the state it is in.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use http::{Request, Response, StatusCode};
use hyper::body::Incoming;
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;
use vanish_contracts::{
    CommandId, EnvironmentId, MessageId,
    MonitorNotificationSourcePullRequestSectionOutcome as Outcome, OrchestrationV2AppThread,
    OrchestrationV2Command, OrchestrationV2CommandMessageDispatch,
    OrchestrationV2CommandMessageDispatchDispatchMode as DispatchMode,
    OrchestrationV2CommandMessageDispatchDispatchModeQueueAfterActive as QueueAfterActive,
    OrchestrationV2HandoffRequestStatus as RequestStatus, OrchestrationV2Notification,
    OrchestrationV2NotificationSource, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2ThreadHandoff as Handoff, OrchestrationV2ThreadHandoffDeparted as Departed,
    OrchestrationV2ThreadHandoffDeparting as Departing,
    OrchestrationV2ThreadHandoffFailed as Failed, OrchestrationV2ThreadHandoffPending as Pending,
    OrchestrationV2ThreadHandoffStep as Step, OrchestrationV2TurnItemHandoffRequest as Card,
    ProjectId, ProviderInstanceId, ThreadHandoffBoundary as Boundary, ThreadHandoffCancelInput,
    ThreadHandoffError, ThreadHandoffErrorReason as Reason, ThreadHandoffOptionsOutput,
    ThreadHandoffOptionsOutputOptionsItem as Place, ThreadHandoffScheduleInput,
    ThreadHandoffStartInput, ThreadId, TurnItemId, lit,
};
use vanish_core::model::{DomainEvent, Error, Publication, ServerCommand};
use vanish_core::store::moved::{
    Readiness, move_requests, moving_handoff, moving_threads, readiness,
};
use vanish_core::store::reads;
use vanish_core::threads::{Threads, is_terminal_run};
use vanish_git::moves::MoveGit;
use vanish_http::Body;

use super::arrive::Arrivals;
use super::depart::{Departures, Halt, Log, ask, silent};
use super::{Question, Target, targets};
use crate::http::CallError;
use crate::{Computer, Directory, Parts, invalid};

const NOT_GIT: &str =
    "This thread's folder is not a Git repository with a commit, so it cannot move.";
const CHOOSE: &str = "Choose the destination project for this thread.";
const ANSWERED: &str = "This request to move the thread was already answered.";
const ARCHIVED: &str = "Unarchive the thread to move it.";
const RUNNING: &str =
    "The thread is running a turn. Choose Move after this turn or wait until it ends.";
const WRITTEN: &str = "A message sent in the meantime keeps this thread here.";
const NO_MOVE: &str = "This thread has no move to cancel.";

/// What an agent suggests to its user.
#[derive(Debug, Clone, Default)]
pub struct Proposal {
    pub environment_id: Option<EnvironmentId>,
    pub project_id: Option<ProjectId>,
    pub continuation_prompt: Option<String>,
}

/// A chat on its way.
#[derive(Clone)]
struct Job {
    cancel: CancellationToken,
    check_again: Arc<Notify>,
    /// Either settled, or a cancellation was recorded and is waiting for the other computer.
    acknowledged: watch::Receiver<bool>,
}

struct Inner {
    threads: Threads,
    departures: Departures,
    arrivals: Arrivals,
    jobs: Mutex<HashMap<String, Job>>,
    tasks: TaskTracker,
    stop: CancellationToken,
}

/// Moves chats. Clones share everything.
#[derive(Clone)]
pub struct Moves(Arc<Inner>);

fn problem(reason: Reason, message: impl Into<String>) -> ThreadHandoffError {
    ThreadHandoffError {
        tag: lit::ThreadHandoffError,
        reason,
        message: message.into(),
        cause: None,
    }
}

fn refused(message: impl Into<String>) -> ThreadHandoffError {
    problem(Reason::Refused, message)
}

fn arrived(label: &str) -> ThreadHandoffError {
    refused(format!("The thread has already arrived on {label}."))
}

fn broken(error: Error) -> ThreadHandoffError {
    tracing::warn!(%error, "a move of a chat met a problem");
    problem(Reason::Failed, error.to_string())
}

/// A command that was turned down says why; that is for the user.
fn turned_down(error: Error) -> ThreadHandoffError {
    refused(error.receipt_message())
}

fn state_name(handoff: &Handoff) -> &'static str {
    match handoff {
        Handoff::Pending(_) => "pending",
        Handoff::Departing(_) => "departing",
        Handoff::Departed(_) => "departed",
        Handoff::Failed(_) => "failed",
    }
}

/// How the state of a chat's move changes.
struct Change<'a> {
    thread_id: &'a ThreadId,
    expected: Option<&'static str>,
    expected_instruction_revision: Option<i64>,
    next: Option<Handoff>,
    /// The move it is about, so that the same step of a later one is its own command.
    move_id: &'a str,
    step: &'a str,
    accept: Option<TurnItemId>,
}

async fn change(threads: &Threads, change: Change<'_>) -> Result<(), Error> {
    let Change {
        thread_id,
        expected,
        expected_instruction_revision,
        next,
        move_id,
        step,
        accept,
    } = change;
    let command_id = CommandId::new(format!("command:handoff:{thread_id}:{move_id}:{step}"));
    let command = ServerCommand::ThreadHandoffUpdate {
        command_id: command_id.map_err(invalid)?,
        thread_id: thread_id.clone(),
        expected: expected.map(str::to_owned),
        expected_instruction_revision,
        expected_handoff_id: (matches!(expected, Some("pending" | "departing"))
            || (expected == Some("failed") && next.is_none()))
        .then(|| move_id.to_owned()),
        handoff: next.map(Box::new),
        accept_request_id: accept,
    };
    threads.dispatch(command).await.map(drop)
}

/// Keeps the state of a chat on its way in the chat itself, where every client sees it.
struct Recorder {
    threads: Threads,
    thread_id: ThreadId,
    now: tokio::sync::Mutex<Departing>,
    acknowledged: watch::Sender<bool>,
    check_again: Arc<Notify>,
}

impl Recorder {
    async fn write(&self, next: Departing, step: &str) -> Result<(), Error> {
        let mut now = self.now.lock().await;
        change(
            &self.threads,
            Change {
                thread_id: &self.thread_id,
                expected: Some("departing"),
                expected_instruction_revision: None,
                next: Some(Handoff::Departing(Box::new(next.clone()))),
                move_id: &next.handoff_id,
                step,
                accept: None,
            },
        )
        .await?;
        *now = next;
        Ok(())
    }
}

impl Log for Recorder {
    async fn step(&self, step: Step) {
        let mut next = self.now.lock().await.clone();
        if next.step == Some(step) {
            return;
        }
        next.step = Some(step);
        let name = format!("{step}:{}", Uuid::new_v4().simple());
        if let Err(error) = self.write(next, &name).await {
            tracing::warn!(%error, "the step of a move could not be shown");
        }
    }

    async fn confirming(&self) -> Result<(), Error> {
        let mut next = self.now.lock().await.clone();
        next.confirming_import = Some(lit::True);
        next.step = Some(Step::Arriving);
        self.write(next, "confirming-import").await
    }

    async fn cancelling(&self) -> Result<(), Error> {
        let mut next = self.now.lock().await.clone();
        next.cancel_requested = Some(lit::True);
        next.step = Some(Step::Waiting);
        self.write(next, "cancel-requested").await
    }

    fn pending(&self) {
        let _ = self.acknowledged.send(true);
    }

    async fn check_again(&self) {
        self.check_again.notified().await;
    }
}

impl Moves {
    pub(crate) fn new(
        parts: &Parts,
        directory: Directory,
        tasks: TaskTracker,
        stop: CancellationToken,
    ) -> Self {
        let (threads, host, assets) = (&parts.threads, &parts.host, &parts.assets);
        let departures = Departures {
            here: parts.here.clone(),
            host: Arc::clone(host),
            threads: threads.clone(),
            assets: assets.clone(),
            directory,
            git: MoveGit::new(host.git()),
            packing: tokio::sync::Mutex::new(()),
            tasks: tasks.clone(),
            stop: stop.clone(),
        };
        let arrivals = Arrivals::new(
            parts.here.clone(),
            Arc::clone(host),
            threads.clone(),
            assets.clone(),
            tasks.clone(),
            stop.clone(),
        );
        Self(Arc::new(Inner {
            threads: threads.clone(),
            departures,
            arrivals,
            jobs: Mutex::default(),
            tasks,
            stop,
        }))
    }

    pub(crate) async fn answer(&self, request: Request<Incoming>) -> Response<Body> {
        self.0.arrivals.answer(request).await
    }

    /// Checks the target again before a manual retry of the first message.
    ///
    /// # Errors
    /// When the destination account or project no longer matches.
    pub async fn check_import(&self, id: &ThreadId) -> Result<(), String> {
        self.0.arrivals.check_import(id).await
    }

    /// Confirms both the project and its landed checkout under the turn's workspace lease.
    ///
    /// # Errors
    /// When the chat moved or the reviewed destination cannot be confirmed.
    pub async fn check_destination(
        &self,
        id: &ThreadId,
        destination: &vanish_contracts::OrchestrationV2ImportDestination,
    ) -> Result<(), String> {
        let thread = self.thread(id).await.map_err(|error| error.message)?;
        self.0
            .arrivals
            .check_destination(&thread, destination)
            .await
    }

    async fn thread(&self, id: &ThreadId) -> Result<OrchestrationV2AppThread, ThreadHandoffError> {
        let id = id.clone();
        let store = &self.0.threads.env().store;
        let thread = store
            .read(move |conn| reads::thread(conn, &id))
            .await
            .map_err(broken)?;
        thread
            .filter(|thread| thread.deleted_at.is_none())
            .ok_or_else(|| problem(Reason::NotFound, "The thread was not found."))
    }

    async fn readiness(&self, id: &ThreadId) -> Result<Readiness, Error> {
        let id = id.clone();
        self.0
            .threads
            .env()
            .store
            .read(move |conn| readiness(conn, &id))
            .await
    }

    async fn folder(&self, thread: &OrchestrationV2AppThread) -> Result<Option<String>, Error> {
        if thread.worktree_path.is_some() {
            return Ok(thread.worktree_path.clone());
        }
        let id = thread.project_id.clone();
        let store = &self.0.threads.env().store;
        let project = store.read(move |conn| reads::project(conn, &id)).await?;
        Ok(project.map(|project| project.workspace_root))
    }

    /// Whether git can carry its files, and otherwise whether it is a chat without a project.
    async fn kind(&self, thread: &OrchestrationV2AppThread) -> Result<Kind, Error> {
        if let Some(folder) = self.folder(thread).await? {
            let git = &self.0.departures.git;
            if git.can_pack(folder.as_ref(), &self.0.stop).await {
                return Ok(Kind::Repository);
            }
        }
        let host = &self.0.departures.host;
        Ok(
            if thread.worktree_path.is_some() && host.is_scratch_project(&thread.project_id).await {
                Kind::Scratch
            } else {
                Kind::Neither
            },
        )
    }

    async fn question(
        &self,
        thread: &OrchestrationV2AppThread,
        kind: Kind,
    ) -> Result<Question, ThreadHandoffError> {
        let depart = &self.0.departures;
        let mut question = Question::for_thread(&*depart.host, thread).map_err(refused)?;
        if kind == Kind::Repository {
            question.repository = depart.repository(thread).await.map_err(broken)?;
        }
        Ok(question)
    }

    /// Where the chat can go, and why it cannot go elsewhere.
    ///
    /// # Errors
    /// When there is no such chat, or this server's records cannot be read.
    pub async fn options(
        &self,
        thread_id: &ThreadId,
    ) -> Result<ThreadHandoffOptionsOutput, ThreadHandoffError> {
        self.check_options(thread_id, None).await
    }

    /// Show remembered names before asking about the checkout. Only a fresh prospect
    /// and a complete source preview can make any of those names selectable.
    ///
    /// # Errors
    /// When a thread, the source checkout or the directory cannot be read.
    pub async fn check_options(
        &self,
        thread_id: &ThreadId,
        updates: Option<&watch::Sender<Option<ThreadHandoffOptionsOutput>>>,
    ) -> Result<ThreadHandoffOptionsOutput, ThreadHandoffError> {
        let thread = self.thread(thread_id).await?;
        let ready = self.readiness(thread_id).await.map_err(broken)?;
        let directory = &self.0.departures.directory;
        let mut output = ThreadHandoffOptionsOutput {
            checking: true,
            preview: None,
            boundary: ready.boundary.filter(|_| ready.running),
            options: Vec::new(),
            scratch: None,
        };
        if let Some(updates) = updates {
            let names = directory.known().await.map_err(broken)?;
            output.options = names.iter().map(checking).collect();
            updates.send_replace(Some(output.clone()));
        }
        let kind = self.kind(&thread).await.map_err(broken)?;
        let question = Arc::new(self.question(&thread, kind).await?);
        output.scratch = Some(kind == Kind::Scratch);
        let mut progress = directory.progress();
        let all = directory.all();
        tokio::pin!(all);
        let mut complete = false;
        let mut previewed = false;
        let preview = async {
            match kind {
                Kind::Neither => Ok(None),
                _ => self
                    .0
                    .departures
                    .preview(&thread, kind == Kind::Scratch, ready.instruction_revision)
                    .await
                    .map(Some)
                    .map_err(refused),
            }
        };
        tokio::pin!(preview);
        let mut asked = JoinSet::new();
        let mut seen = std::collections::HashSet::new();
        let mut pending = std::collections::VecDeque::new();
        let mut checked: HashMap<EnvironmentId, Place> = HashMap::new();
        loop {
            while asked.len() < 6
                && let Some(computer) = pending.pop_front()
            {
                let question = Arc::clone(&question);
                asked.spawn(async move { place(computer, kind, &question).await });
            }
            if complete && previewed && asked.is_empty() {
                output.checking = false;
                return Ok(output);
            }
            let found = tokio::select! {
                result = &mut all, if !complete => {
                    complete = true;
                    Some(result.map_err(broken)?)
                }
                Ok(()) = progress.changed(), if !complete => {
                    progress.borrow_and_update().as_ref().map(|look| look.found.clone())
                }
                result = &mut preview, if !previewed => {
                    output.preview = result?;
                    previewed = true;
                    None
                }
                Some(answer) = asked.join_next(), if !asked.is_empty() => {
                    let answer = answer.map_err(|error| refused(error.to_string()))?;
                    checked.insert(answer.environment_id.clone(), answer);
                    None
                }
            };
            if let Some(computers) = found {
                if complete {
                    // Names no longer in the tailnet drop out of the list.
                    output.options = computers.iter().map(checking).collect();
                }
                for computer in computers {
                    if !seen.insert(computer.environment_id.clone()) {
                        continue;
                    }
                    if !complete
                        && !output
                            .options
                            .iter()
                            .any(|row| row.environment_id == computer.environment_id)
                    {
                        output.options.push(checking(&computer));
                    }
                    pending.push_back(computer);
                }
            }
            if previewed {
                for option in &mut output.options {
                    if let Some(answer) = checked.get(&option.environment_id) {
                        option.clone_from(answer);
                    }
                }
            }
            if let Some(updates) = updates {
                updates.send_if_modified(|previous| {
                    if previous.as_ref() == Some(&output) {
                        return false;
                    }
                    *previous = Some(output.clone());
                    true
                });
            }
        }
    }

    /// Match even an explicitly supplied project against a fresh answer from that computer.
    async fn destination(
        &self,
        thread: &OrchestrationV2AppThread,
        computer: Computer,
        asked: Option<&ProjectId>,
        selected: Option<&Target>,
    ) -> Result<Target, ThreadHandoffError> {
        let kind = self.kind(thread).await.map_err(broken)?;
        let mut question = self.question(thread, kind).await?;
        question.project_id = asked.cloned();
        let found = place(computer, kind, &question).await;
        choose(&found, asked, selected)
    }

    async fn cards(&self, thread_id: &ThreadId) -> Result<Vec<Card>, ThreadHandoffError> {
        let id = thread_id.clone();
        let store = &self.0.threads.env().store;
        store
            .read(move |conn| move_requests(conn, &id))
            .await
            .map_err(broken)
    }

    async fn record(&self, card: Card, status: RequestStatus) -> Result<(), ThreadHandoffError> {
        let (Some(run_id), Some(node_id)) = (card.run_id, card.node_id) else {
            return Err(refused(ANSWERED));
        };
        let command_id = CommandId::new(format!("handoff-request:{}:{status}", card.id));
        let command = ServerCommand::HandoffRequestRecord {
            command_id: command_id.map_err(invalid).map_err(broken)?,
            thread_id: card.thread_id,
            run_id,
            node_id,
            turn_item_id: card.id,
            environment_id: card.environment_id,
            label: card.label,
            project_id: card.project_id,
            continuation_prompt: card.continuation_prompt,
            handoff_status: status,
            accepted_environment_id: None,
            accepted_label: None,
        };
        self.0
            .threads
            .dispatch(command)
            .await
            .map(drop)
            .map_err(turned_down)
    }

    /// Ends the requests still open, which a newer one or a move by other means replaces.
    async fn close_cards(&self, thread_id: &ThreadId) -> Result<(), ThreadHandoffError> {
        for card in self.cards(thread_id).await? {
            if card.handoff_status == RequestStatus::Pending {
                self.record(card, RequestStatus::Cancelled).await?;
            }
        }
        Ok(())
    }

    fn may_start(
        thread: &OrchestrationV2AppThread,
    ) -> Result<Option<&'static str>, ThreadHandoffError> {
        if thread.archived_at.is_some() {
            return Err(refused(ARCHIVED));
        }
        if matches!(thread.imported_turn, Some(Some(_))) {
            return Err(refused(
                "Retry or replace the imported instruction before moving this chat again.",
            ));
        }
        match &thread.handoff {
            Some(
                handoff @ (Handoff::Pending(_) | Handoff::Departing(_) | Handoff::Departed(_)),
            ) => {
                let state = state_name(handoff);
                Err(refused(format!("This thread's move is already {state}.")))
            }
            handoff => Ok(handoff.as_ref().map(state_name)),
        }
    }

    /// Shows a card that asks the user to move the chat. Nothing moves before a client answers it
    /// with [`Self::start`]. Returns the name of the computer it suggests.
    ///
    /// # Errors
    /// When the chat moves already, or `account` has no turn under way in it.
    pub async fn propose(
        &self,
        thread_id: &ThreadId,
        account: &ProviderInstanceId,
        proposal: Proposal,
    ) -> Result<Option<String>, ThreadHandoffError> {
        let thread = self.thread(thread_id).await?;
        Self::may_start(&thread)?;
        let id = thread_id.clone();
        let store = &self.0.threads.env().store;
        let runs = store
            .read(move |conn| reads::runs(conn, &id))
            .await
            .map_err(broken)?;
        // The card belongs to the turn that asks.
        let run = runs
            .into_iter()
            .filter(|run| {
                matches!(
                    run.status,
                    RunStatus::Preparing
                        | RunStatus::Starting
                        | RunStatus::Running
                        | RunStatus::Waiting
                )
            })
            .max_by_key(|run| run.ordinal)
            .filter(|run| run.provider_instance_id == *account);
        let place = run.and_then(|run| Some((run.id, run.root_node_id?)));
        let Some((run_id, node_id)) = place else {
            return Err(refused(
                "Asking to move a thread requires an active run of that thread's own agent.",
            ));
        };
        let label = match &proposal.environment_id {
            Some(id) => self
                .0
                .departures
                .directory
                .label(id)
                .await
                .map_err(broken)?,
            None => None,
        };
        self.close_cards(thread_id).await?;
        let item = Uuid::new_v4().simple();
        let item = TurnItemId::new(format!("turn-item:handoff-request:{item}"));
        let turn_item_id = item.map_err(invalid).map_err(broken)?;
        let pending = RequestStatus::Pending;
        let command_id = CommandId::new(format!("handoff-request:{turn_item_id}:{pending}"));
        let command = ServerCommand::HandoffRequestRecord {
            command_id: command_id.map_err(invalid).map_err(broken)?,
            thread_id: thread_id.clone(),
            run_id,
            node_id,
            turn_item_id,
            // A project means something only on the computer it is on.
            project_id: proposal
                .project_id
                .filter(|_| proposal.environment_id.is_some()),
            environment_id: proposal.environment_id,
            label: label.clone(),
            continuation_prompt: proposal.continuation_prompt,
            handoff_status: pending,
            accepted_environment_id: None,
            accepted_label: None,
        };
        self.0
            .threads
            .dispatch(command)
            .await
            .map_err(turned_down)?;
        Ok(label)
    }

    /// Begins to move a chat, for its user. With `turn_item_id` it accepts that request of its
    /// agent, and while the turn that asked still runs, the chat moves when it ends. Returns at
    /// once with the state the move is in; the chat shows how it goes on.
    ///
    /// # Errors
    /// When the chat cannot move there now; the text says why.
    pub async fn start(
        &self,
        input: ThreadHandoffStartInput,
    ) -> Result<Handoff, ThreadHandoffError> {
        self.start_with(input, None).await
    }

    /// Schedules exactly the turn shown by the client. Never falls back to an immediate move.
    ///
    /// # Errors
    /// If this turn, its instructions or the confirmed destination changed.
    pub async fn schedule(
        &self,
        input: ThreadHandoffScheduleInput,
    ) -> Result<Handoff, ThreadHandoffError> {
        let start = ThreadHandoffStartInput {
            thread_id: input.thread_id,
            continuation_prompt: input.continuation_prompt,
            preview_revision: input.preview_revision,
            environment_id: input.target.environment_id.clone(),
            project_id: input
                .target
                .project
                .as_ref()
                .map(|project| project.id.clone()),
            target: Some(input.target),
            turn_item_id: None,
        };
        self.start_with(start, Some((input.boundary, input.stop_first)))
            .await
    }

    async fn start_with(
        &self,
        input: ThreadHandoffStartInput,
        schedule: Option<(Boundary, bool)>,
    ) -> Result<Handoff, ThreadHandoffError> {
        let thread_id = &input.thread_id;
        let thread = self.thread(thread_id).await?;
        let current = Self::may_start(&thread)?;
        let ready = self.readiness(thread_id).await.map_err(broken)?;
        let request = match &input.turn_item_id {
            None => None,
            Some(id) => {
                let mut cards = self.cards(thread_id).await?.into_iter();
                let card = cards
                    .find(|card| card.id == *id && card.handoff_status == RequestStatus::Pending);
                Some(card.ok_or_else(|| refused(ANSWERED))?)
            }
        };
        let directory = &self.0.departures.directory;
        let computer = directory
            .find(&input.environment_id)
            .await
            .map_err(broken)?;
        let computer = computer.ok_or_else(|| refused("That computer is not known here."))?;
        // A proposal can put a machine first, but the choice of project is the user's.
        let label = computer.label.clone();
        let asked = input.project_id.as_ref().or_else(|| {
            input
                .target
                .as_ref()
                .and_then(|target| target.project.as_ref())
                .map(|project| &project.id)
        });
        let target = self
            .destination(&thread, computer, asked, input.target.as_ref())
            .await?;
        if asked.is_none()
            && let Some(suggested) = request
                .as_ref()
                .filter(|card| card.environment_id.as_ref() == Some(&input.environment_id))
                .and_then(|card| card.project_id.as_ref())
            && target.project.as_ref().map(|project| &project.id) != Some(suggested)
        {
            return Err(refused(targets::CHANGED));
        }
        let project_id = target.project.as_ref().map(|project| project.id.clone());
        let target = Some(Box::new(target));

        let handoff_id = Uuid::new_v4().simple().to_string();
        let continuation_prompt = input
            .continuation_prompt
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        if continuation_prompt.is_some_and(|text| text.encode_utf16().count() > 4_000) {
            return Err(refused(
                "Shorten the continuation summary to 4,000 characters.",
            ));
        }
        let continuation_prompt = continuation_prompt.map(str::to_owned).or_else(|| {
            request
                .as_ref()
                .and_then(|request| request.continuation_prompt.clone())
        });
        if input.preview_revision.as_ref().is_some_and(|revision| {
            revision.len() != 64 || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            return Err(refused("Review the files in the move again."));
        }
        let accept = request.as_ref().map(|request| request.id.clone());
        let first = |next: Handoff| {
            let step = state_name(&next);
            Change {
                thread_id,
                expected: current,
                expected_instruction_revision: Some(ready.instruction_revision),
                next: Some(next),
                move_id: &handoff_id,
                step,
                accept: accept.clone(),
            }
        };
        let threads = &self.0.threads;
        if schedule.is_some() || ready.running {
            let (boundary, stop_first) = match schedule {
                Some((boundary, stop_first)) => (Some(boundary), stop_first),
                None => {
                    let card = request.as_ref().ok_or_else(|| refused(RUNNING))?;
                    if card.run_id.as_ref()
                        != ready.boundary.as_ref().map(|boundary| &boundary.run_id)
                    {
                        return Err(refused(WRITTEN));
                    }
                    (ready.boundary, false)
                }
            };
            let pending = Handoff::Pending(Pending {
                state: lit::Pending,
                preview_revision: input.preview_revision,
                boundary: boundary.map(Box::new),
                stop_first,
                target,
                handoff_id: handoff_id.clone(),
                environment_id: input.environment_id.clone(),
                label,
                project_id,
                continuation_prompt,
                accepted_at: Some(crate::now().to_string()),
            });
            change(threads, first(pending)).await.map_err(turned_down)?;
            // A stop can settle before this command returns.
            self.settle(thread_id).await.map_err(broken)?;
        } else {
            let departing = Handoff::Departing(Box::new(Departing {
                boundary: None,
                preview_revision: input.preview_revision,
                state: lit::Departing,
                target,
                handoff_id: handoff_id.clone(),
                environment_id: input.environment_id.clone(),
                label,
                project_id,
                continuation_prompt,
                confirming_import: None,
                cancel_requested: None,
                step: Some(Step::Packing),
            }));
            change(threads, first(departing))
                .await
                .map_err(turned_down)?;
            self.job(thread_id, &handoff_id);
        }
        if request.is_none()
            && let Err(error) = self.close_cards(thread_id).await
        {
            tracing::warn!(
                error = error.message,
                "an open request to move a chat stays open"
            );
        }
        self.thread(thread_id)
            .await?
            .handoff
            .ok_or_else(|| refused(WRITTEN))
    }

    /// Declines a request, stops a move at whatever step it is, or puts a failed one away.
    ///
    /// # Errors
    /// When there is nothing to cancel, or the chat has arrived there already.
    pub async fn cancel(&self, input: ThreadHandoffCancelInput) -> Result<(), ThreadHandoffError> {
        let thread_id = &input.thread_id;
        if let Some(id) = &input.turn_item_id {
            let mut cards = self.cards(thread_id).await?.into_iter();
            let card = cards
                .find(|card| card.id == *id && card.handoff_status == RequestStatus::Pending)
                .ok_or_else(|| refused(ANSWERED))?;
            return self.record(card, RequestStatus::Declined).await;
        }
        let handoff = self.thread(thread_id).await?.handoff;
        let is_asked = |id: &str| input.handoff_id.as_deref().is_none_or(|asked| asked == id);
        let (move_id, expected, step) = match &handoff {
            Some(Handoff::Pending(pending)) => (&pending.handoff_id, "pending", "cancel"),
            Some(Handoff::Failed(failed)) => (&failed.handoff_id, "failed", "dismiss"),
            Some(Handoff::Departing(departing)) if is_asked(&departing.handoff_id) => {
                return self.stop_job(thread_id, &departing.handoff_id).await;
            }
            Some(Handoff::Departed(departed)) if is_asked(&departed.handoff_id) => {
                return Err(arrived(&departed.label));
            }
            _ => return Err(refused(NO_MOVE)),
        };
        if !is_asked(move_id) {
            return Err(refused(NO_MOVE));
        }
        let clear = Change {
            thread_id,
            expected: Some(expected),
            expected_instruction_revision: None,
            next: None,
            move_id,
            step,
            accept: None,
        };
        if let Err(error) = change(&self.0.threads, clear).await {
            // The same move may have crossed the safe boundary after the read above.
            if expected == "pending" {
                match self.thread(thread_id).await?.handoff {
                    Some(Handoff::Departing(now)) if now.handoff_id == *move_id => {
                        return self.stop_job(thread_id, move_id).await;
                    }
                    Some(Handoff::Departed(now)) if now.handoff_id == *move_id => {
                        return Err(arrived(&now.label));
                    }
                    _ => {}
                }
            }
            return Err(turned_down(error));
        }
        Ok(())
    }

    async fn stop_job(
        &self,
        thread_id: &ThreadId,
        move_id: &str,
    ) -> Result<(), ThreadHandoffError> {
        let mut job = self.job(thread_id, move_id);
        if job.cancel.is_cancelled() {
            job.check_again.notify_one();
        } else {
            job.cancel.cancel();
        }
        let _ = job.acknowledged.wait_for(|done| *done).await;
        match self.thread(thread_id).await?.handoff {
            Some(Handoff::Departed(departed)) => Err(arrived(&departed.label)),
            Some(Handoff::Departing(handoff)) if handoff.cancel_requested.is_none() => {
                Err(refused("Could not save the cancellation. Try again."))
            }
            _ => Ok(()),
        }
    }

    /// The work that brings a chat over, begun if it does not run.
    fn job(&self, thread_id: &ThreadId, move_id: &str) -> Job {
        let mut jobs = self.0.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(job) = jobs.get(move_id) {
            return job.clone();
        }
        let (told, acknowledged) = watch::channel(false);
        let job = Job {
            cancel: self.0.stop.child_token(),
            check_again: Arc::new(Notify::new()),
            acknowledged,
        };
        jobs.insert(move_id.to_owned(), job.clone());
        let (this, id, move_id) = (self.clone(), thread_id.clone(), move_id.to_owned());
        let worker = job.clone();
        self.0.tasks.spawn(async move {
            if let Err(error) = this.depart(&id, &move_id, &worker, told.clone()).await {
                tracing::error!(%error, "the state of a move could not be written down");
            }
            this.0
                .jobs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&move_id);
            let _ = told.send(true);
        });
        job
    }

    async fn depart(
        &self,
        id: &ThreadId,
        move_id: &str,
        job: &Job,
        acknowledged: watch::Sender<bool>,
    ) -> Result<(), Error> {
        let read = id.clone();
        let store = &self.0.threads.env().store;
        let Some(thread) = store.read(move |conn| reads::thread(conn, &read)).await? else {
            return Ok(());
        };
        let Some(Handoff::Departing(handoff)) = thread.handoff.clone() else {
            return Ok(());
        };
        if handoff.handoff_id != move_id {
            return Ok(());
        }
        if handoff.cancel_requested.is_some() {
            job.cancel.cancel();
        }
        // The startup sweep also removes outgoing parcels left by a previous process.
        if handoff.confirming_import.is_none() {
            tokio::select! {
                biased;
                () = job.cancel.cancelled() => {}
                ready = self.0.arrivals.recover() => ready?,
            }
        }
        let recorder = Recorder {
            threads: self.0.threads.clone(),
            thread_id: id.clone(),
            now: tokio::sync::Mutex::new((*handoff).clone()),
            acknowledged,
            check_again: job.check_again.clone(),
        };
        let outcome = self
            .0
            .departures
            .run(&thread, &handoff, &job.cancel, &recorder)
            .await;
        let Departing {
            handoff_id,
            environment_id,
            label,
            ..
        } = *handoff;
        let held = matches!(outcome, Err(Halt::Blocked(_)));
        let (next, step) = match outcome {
            Err(Halt::Stopped) => return Ok(()),
            Err(Halt::Failed(last_error) | Halt::Blocked(last_error)) => {
                let failed = Failed {
                    state: Default::default(),
                    handoff_id,
                    environment_id,
                    label,
                    last_error,
                };
                return if held {
                    self.hold(id, "departing", failed).await
                } else {
                    self.fail(id, "departing", failed).await
                };
            }
            Err(Halt::Cancelled) => (None, "cancel-by-user"),
            Ok(thread_id) => {
                let departed = Departed {
                    state: lit::Departed,
                    handoff_id: handoff_id.clone(),
                    environment_id,
                    label,
                    thread_id,
                };
                (Some(Handoff::Departed(departed)), "departed")
            }
        };
        let end = Change {
            thread_id: id,
            expected: Some("departing"),
            expected_instruction_revision: None,
            next,
            move_id: &handoff_id,
            step,
            accept: None,
        };
        change(&self.0.threads, end).await
    }

    /// A safety check must not start another turn, even when the move came from an agent.
    async fn hold(
        &self,
        id: &ThreadId,
        expected: &'static str,
        failed: Failed,
    ) -> Result<(), Error> {
        let move_id = failed.handoff_id.clone();
        let end = Change {
            thread_id: id,
            expected: Some(expected),
            expected_instruction_revision: None,
            next: Some(Handoff::Failed(failed)),
            move_id: &move_id,
            step: if expected == "pending" {
                "held"
            } else {
                "failed"
            },
            accept: None,
        };
        change(&self.0.threads, end).await
    }

    /// Ends a move as failed. An agent whose request the user accepted waits for the move since
    /// its turn ended, so it is woken with the reason.
    async fn fail(
        &self,
        id: &ThreadId,
        expected: &'static str,
        failed: Failed,
    ) -> Result<(), Error> {
        let Failed {
            handoff_id,
            label,
            last_error,
            ..
        } = failed.clone();
        self.hold(id, expected, failed).await?;
        let read = id.clone();
        let store = &self.0.threads.env().store;
        let (thread, cards) = store
            .read(move |conn| Ok((reads::thread(conn, &read)?, move_requests(conn, &read)?)))
            .await?;
        let is_open = thread
            .is_some_and(|thread| thread.archived_at.is_none() && thread.deleted_at.is_none());
        let asked = cards
            .iter()
            .any(|card| card.accepted_handoff_id.as_ref() == Some(&handoff_id));
        if !is_open || !asked {
            return Ok(());
        }
        let command_id = CommandId::new(format!("command:handoff:{id}:{handoff_id}:tell-agent"));
        let message_id = MessageId::new(format!("message:handoff-failed:{handoff_id}"));
        let text = format!(
            "The user accepted moving this thread to {label}, but the move failed: {last_error} The thread stays here."
        );
        let command_id = command_id.map_err(invalid)?;
        let message_id = message_id.map_err(invalid)?;
        let message = OrchestrationV2CommandMessageDispatch {
            notification: Some(OrchestrationV2Notification {
                source: OrchestrationV2NotificationSource::BackgroundTask,
                source_run_id: None,
                outcome: Outcome::Failed,
                summary: format!("Could not move to {label}"),
                detail: None,
                threads: None,
            }),
            dispatch_mode: DispatchMode::QueueAfterActive(QueueAfterActive {
                r#type: lit::QueueAfterActive,
            }),
            ..crate::plain_message(id.clone(), command_id, message_id, text)
        };
        let message = OrchestrationV2Command::MessageDispatch(Box::new(message));
        self.0.threads.dispatch(message).await.map(drop)
    }

    /// Lets a chat go whose turn has ended, and goes on with one a stop cut off.
    async fn settle(&self, id: &ThreadId) -> Result<(), Error> {
        let read = id.clone();
        let store = &self.0.threads.env().store;
        let current = store.read(move |conn| moving_handoff(conn, &read)).await?;
        let pending = match current {
            Some(Handoff::Departing(departing)) => {
                self.job(id, &departing.handoff_id);
                return Ok(());
            }
            Some(Handoff::Pending(pending)) => pending,
            _ => return Ok(()),
        };
        let held = |reason: String| Failed {
            state: Default::default(),
            handoff_id: pending.handoff_id.clone(),
            environment_id: pending.environment_id.clone(),
            label: pending.label.clone(),
            last_error: reason,
        };
        match self.readiness(id).await?.depart(Some(&pending)) {
            Ok(false) => return Ok(()),
            Err(reason) => return self.hold(id, "pending", held(reason.to_owned())).await,
            Ok(true) => {}
        }
        let departing = Departing {
            boundary: pending.boundary,
            preview_revision: pending.preview_revision,
            state: lit::Departing,
            target: pending.target,
            handoff_id: pending.handoff_id.clone(),
            environment_id: pending.environment_id.clone(),
            label: pending.label.clone(),
            project_id: pending.project_id,
            continuation_prompt: pending.continuation_prompt,
            confirming_import: None,
            cancel_requested: None,
            step: Some(Step::Packing),
        };
        let next = Change {
            thread_id: id,
            expected: Some("pending"),
            expected_instruction_revision: None,
            next: Some(Handoff::Departing(Box::new(departing))),
            move_id: &pending.handoff_id,
            step: "departing",
            accept: None,
        };
        if let Err(error) = change(&self.0.threads, next).await {
            // If newer instructions won the transaction, show why the chat stayed. The id
            // guard also protects a cancelled or replaced move against this late result.
            return self
                .hold(id, "pending", held(error.receipt_message()))
                .await;
        }
        self.job(id, &pending.handoff_id);
        Ok(())
    }

    pub(crate) async fn settle_all(&self) {
        let moving = self.0.threads.env().store.read(moving_threads).await;
        match moving {
            Ok(moving) => {
                for id in moving {
                    self.settle_logged(&id).await;
                }
            }
            Err(error) => tracing::error!(%error, "could not look for chats that move"),
        }
    }

    async fn settle_logged(&self, id: &ThreadId) {
        // A cancel or a second look may have been faster; the state then says so.
        if let Err(error) = self.settle(id).await {
            tracing::warn!(%error, thread = id.as_str(), "a move could not go on");
        }
    }

    /// Goes on with the moves a stop cut off.
    pub(crate) async fn recover(&self) {
        if let Err(error) = self.0.arrivals.recover().await {
            tracing::error!(%error, "could not go on with chats that were arriving");
        }
        self.settle_all().await;
    }

    pub(crate) async fn notice(&self, publication: &Publication) {
        for id in released(publication) {
            self.settle_logged(&id).await;
        }
    }
}

/// A turn ended, an instruction or approval arrived, or an unanswered stop needs attention.
fn released(publication: &Publication) -> Vec<ThreadId> {
    publication
        .events
        .iter()
        .filter_map(|stored| match &stored.event {
            DomainEvent::RunUpdated(event) if is_terminal_run(event.payload.status) => {
                Some(event.payload.thread_id.clone())
            }
            DomainEvent::MessageUpdated(event)
                if event.payload.role
                    == vanish_contracts::OrchestrationV2LatestVisibleMessageSummaryRole::User =>
            {
                Some(event.thread_id.clone())
            }
            DomainEvent::RuntimeRequestUpdated(event)
                if event.payload.status
                    == vanish_contracts::OrchestrationV2RuntimeRequestStatus::Pending =>
            {
                Some(event.thread_id.clone())
            }
            DomainEvent::TurnItemUpdated(event)
                if matches!(&event.payload,
                vanish_contracts::OrchestrationV2TurnItem::RunInterruptRequest(request)
                    if request.unresponsive_at.is_some()) =>
            {
                Some(event.thread_id.clone())
            }
            DomainEvent::ThreadArchived(event) if event.r#type.as_str() == "thread.unarchived" => {
                Some(event.thread_id.clone())
            }
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Repository,
    /// A folder of its own, without a project.
    Scratch,
    Neither,
}

/// Whether a chat can go to a computer.
fn checking(computer: &Computer) -> Place {
    Place {
        environment_id: computer.environment_id.clone(),
        label: computer.label.clone(),
        project_id: None,
        reason: Some("Checking…".to_owned()),
        project_selection_required: None,
        project_choices: None,
        targets: None,
        suggested_instance_id: None,
    }
}

async fn place(computer: Computer, kind: Kind, question: &Question) -> Place {
    let Computer {
        environment_id,
        label,
        address,
    } = computer;
    let found = |project_id, reason: Option<String>| Place {
        environment_id: environment_id.clone(),
        label: label.clone(),
        project_id,
        reason,
        project_selection_required: None,
        project_choices: None,
        targets: None,
        suggested_instance_id: None,
    };
    let Some(address) = address else {
        return found(None, Some("Not answering right now.".to_owned()));
    };
    if kind == Kind::Neither {
        return found(None, Some(NOT_GIT.to_owned()));
    }
    if kind == Kind::Repository && question.repository.is_none() {
        return found(
            None,
            Some("Set a Git remote for this repository before moving the thread.".to_owned()),
        );
    }
    let prospect = match ask(&address, question).await {
        Ok(prospect) => prospect,
        Err(CallError::Refused {
            status: StatusCode::NOT_FOUND,
            ..
        }) => {
            return found(None, Some(format!("Update Vanish on {label} first.")));
        }
        Err(CallError::Refused { message, .. }) => return found(None, Some(message)),
        Err(_) => return found(None, Some(silent(&label))),
    };
    if let Some(reason) = prospect.refusal {
        return found(None, Some(reason));
    }
    if prospect
        .targets
        .iter()
        .any(|target| target.environment_id != environment_id || !question.accepts(target))
    {
        return found(None, Some(targets::CHANGED.to_owned()));
    }
    let projects = prospect.projects;
    let project_id = match projects.as_slice() {
        [one] => Some(one.id.clone()),
        _ => None,
    };
    let missing = kind == Kind::Repository && project_id.is_none();
    let reason = match &question.repository {
        Some(key) if projects.is_empty() => Some(format!(
            "No project there has this repository ({key}). Add it there first."
        )),
        Some(_) if missing => Some(CHOOSE.to_owned()),
        _ => None,
    };
    Place {
        project_selection_required: missing.then_some(true),
        project_choices: (!projects.is_empty()).then_some(projects),
        suggested_instance_id: targets::suggested(
            &prospect.targets,
            question.source_identity.as_deref(),
        ),
        targets: Some(prospect.targets),
        ..found(project_id, reason)
    }
}

fn choose(
    found: &Place,
    asked: Option<&ProjectId>,
    selected: Option<&Target>,
) -> Result<Target, ThreadHandoffError> {
    let offered = found.targets.as_deref().unwrap_or_default();
    if offered.is_empty() {
        let reason = found.reason.as_deref().unwrap_or(targets::CHANGED);
        return Err(refused(reason));
    }
    if selected.is_none() && found.suggested_instance_id.is_none() {
        return Err(refused("Choose an account on the destination machine."));
    }
    if asked.is_none() && found.project_selection_required == Some(true) {
        return Err(problem(Reason::ProjectRequired, CHOOSE));
    }
    let project = asked.or(found.project_id.as_ref());
    let mut matching = offered.iter().filter(|target| {
        target.project.as_ref().map(|p| &p.id) == project
            && match selected {
                Some(selected) => selected == *target,
                None => Some(&target.instance_id) == found.suggested_instance_id.as_ref(),
            }
    });
    let Some(target) = matching.next().filter(|_| matching.next().is_none()) else {
        return Err(refused(targets::CHANGED));
    };
    if let Some(reason) = &target.reason {
        return Err(refused(reason));
    }
    if !target.model_available || target.project_enabled == Some(false) {
        return Err(refused(targets::CHANGED));
    }
    Ok(target.clone())
}
