//! What two Vanish servers of the same person do for each other: a chat moves to another computer,
//! and an agent gives work to one there. Nothing stays open between them while they have nothing
//! to say. See README.md.

mod directory;
mod host;
mod http;
mod moves;
mod work;

use std::sync::Arc;

use hyper::body::Incoming;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use vanish_assets::Assets;
use vanish_contracts::{
    CommandId, EnvironmentId, MessageId, OrchestrationV2Actor,
    OrchestrationV2CommandMessageDispatch, OrchestrationV2CommandMessageDispatchDispatchMode,
    OrchestrationV2CommandMessageDispatchDispatchModeStartImmediately as StartImmediately,
    OrchestrationV2CreationSource, ThreadId, lit,
};
use vanish_core::model::Error;
use vanish_core::threads::Threads;
use vanish_db::{Database, Schema};
use vanish_http::{Body, empty};

pub use directory::{Computer, Directory, Listed, Neighbours, OwnTailnet, Place};
pub use host::{Host, Worktrees};
pub use http::{Address, CallError, call};
pub use moves::{Moves, Proposal};
pub use work::Work;

use work::Workplace;

/// The tables of this crate, for the server's database.
pub const SCHEMA: Schema = directory::SCHEMA;
/// What servers ask each other is below this path.
pub const PATH: &str = "/api/peer/";

/// What the server gives.
pub struct Parts {
    pub here: EnvironmentId,
    pub db: Database,
    pub threads: Threads,
    pub assets: Assets,
    pub host: Arc<dyn Host>,
    pub neighbours: Arc<dyn Neighbours>,
}

/// The other computers of this person.
pub struct Peers {
    pub directory: Directory,
    pub moves: Moves,
    pub work: Work,
    workplace: Workplace,
    threads: Threads,
    stop: CancellationToken,
    tasks: TaskTracker,
}

impl Peers {
    #[must_use]
    pub fn new(parts: Parts) -> Self {
        let (stop, tasks) = (CancellationToken::new(), TaskTracker::new());
        let directory = Directory::new(
            parts.here.clone(),
            parts.db.clone(),
            parts.neighbours.clone(),
        );
        let moves = Moves::new(&parts, directory.clone(), tasks.clone(), stop.clone());
        let work = Work::new(
            parts.here,
            parts.threads.clone(),
            directory.clone(),
            tasks.clone(),
            stop.clone(),
        );
        let workplace = Workplace(parts.threads.clone());
        Self {
            directory,
            moves,
            work,
            workplace,
            threads: parts.threads,
            stop,
            tasks,
        }
    }

    /// Answers another server. The caller has checked that it belongs to the same person.
    pub async fn answer(&self, request: ::http::Request<Incoming>) -> ::http::Response<Body> {
        let path = request.uri().path();
        if path.starts_with(moves::PATH) {
            return self.moves.answer(request).await;
        }
        if path.starts_with(work::PATH) {
            return self.workplace.answer(request).await;
        }
        empty(::http::StatusCode::NOT_FOUND)
    }

    /// Goes on with what a stop cut off, then follows the chats that wait to move and the tasks on
    /// other computers. Ends with [`Self::stop`].
    pub async fn run(&self) {
        let mut published = self.threads.env().store.subscribe();
        self.moves.recover().await;
        self.work.follow_all().await;
        loop {
            let publication = tokio::select! {
                publication = published.recv() => publication,
                () = self.stop.cancelled() => return,
            };
            match publication {
                Ok(publication) => {
                    self.work.notice(&publication);
                    self.moves.notice(&publication).await;
                }
                Err(RecvError::Lagged(_)) => {
                    self.work.follow_all().await;
                    self.moves.settle_all().await;
                }
                Err(RecvError::Closed) => return,
            }
        }
    }

    /// Ends what is under way so that the next start can go on with it.
    pub async fn stop(&self) {
        self.stop.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }
}

fn invalid(error: impl std::fmt::Display) -> Error {
    Error::StoredRecord {
        table: "peers",
        cause: error.to_string(),
    }
}

fn now() -> vanish_contracts::DateTimeUtc {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis())
        .ok()
        .and_then(|millis| vanish_contracts::DateTimeUtc::from_epoch_millis(millis).ok())
        .unwrap_or_default()
}

/// A message that starts a turn, with everything else left out.
fn plain_message(
    thread_id: ThreadId,
    command_id: CommandId,
    message_id: MessageId,
    text: String,
) -> OrchestrationV2CommandMessageDispatch {
    OrchestrationV2CommandMessageDispatch {
        r#type: Default::default(),
        notification: None,
        created_by: OrchestrationV2Actor::Agent,
        creation_source: OrchestrationV2CreationSource::Server,
        scheduled_task_id: None,
        sender_thread_id: None,
        linked_sender: None,
        idle_compaction: None,
        fresh_context: None,
        output_schema: None,
        command_id,
        thread_id,
        message_id,
        text,
        context: None,
        attachments: Vec::new(),
        title_seed: None,
        model_selection: None,
        modes: None,
        source_plan_ref: None,
        restart_continuation_of_run_id: None,
        usage_limit_continuation_of_run_id: None,
        manual_continuation_of_run_id: None,
        steer_follow_up_of_run_id: None,
        steer_follow_up_after_run_ordinal: None,
        usage_limit_recovery_request_id: None,
        delivery_intent: None,
        explicit_queue: None,
        delegated_completion: None,
        dispatch_mode: OrchestrationV2CommandMessageDispatchDispatchMode::StartImmediately(
            StartImmediately {
                r#type: lit::StartImmediately,
            },
        ),
    }
}
