//! Subscriptions for clients (`ThreadStream.ts`, `ShellStream.ts`, `CommandOutputHub.ts`) and the
//! single-answer reads of the `orchestration.*` methods: committed events become `vanish_rpc` stream
//! items.

pub mod attention;
mod delta;
mod feed;
mod live;
mod output;
mod shell;
mod thread;
mod unary;

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::watch;
use vanish_contracts::lit;
use vanish_contracts::{
    OrchestrationSearchThreadsError as SearchThreadsError,
    OrchestrationV2CommandOutputError as CommandOutputError,
    OrchestrationV2GetShellSnapshotError as ShellError,
    OrchestrationV2GetThreadProjectionError as ProjectionError,
    OrchestrationV2SearchThreadError as FindError,
    OrchestrationV2SearchThreadsResult as SearchThreadsResult, ThreadId,
};
use vanish_rpc::{Exit, Pacing, Request, Service, Sink};

use crate::Env;
use crate::model::Error;
use crate::read::Identities;
pub use live::{Live, Viewing};

use feed::{Outlet, Stop};

const SUBSCRIBE_SHELL: &str = "orchestration.subscribeShell";
const SUBSCRIBE_THREAD: &str = "orchestration.subscribeThread";
const SUBSCRIBE_COMMAND_OUTPUT: &str = "orchestration.subscribeCommandOutput";
const SUBSCRIBE_PROMPT_SUGGESTION: &str = "orchestration.subscribePromptSuggestion";
const SUBSCRIBE_ATTENTION: &str = crate::model::SUBSCRIBE_ATTENTION_METHOD;
const GET_THREAD_PROJECTION: &str = "orchestration.getThreadProjection";
const GET_TURN_ITEM: &str = "orchestration.getTurnItem";
const SEARCH_THREADS: &str = "orchestration.searchThreads";
const SEARCH_THREAD: &str = "orchestration.searchThread";
const SEARCH_THREAD_STREAM: &str = "orchestration.searchThreadStream";
const GET_OLDER_SETTLED: &str = "orchestration.getOlderSettledThreads";
const GET_ARCHIVED_SHELL: &str = "orchestration.getArchivedShellSnapshot";
const GET_THREAD_FAMILY: &str = "orchestration.getThreadFamily";
const GET_THREAD_TITLES: &str = "orchestration.getThreadTitles";
const GET_THREAD_LINK_METADATA: &str = "orchestration.getThreadLinkMetadata";

/// The core's side of the subscribe methods and of the reads that answer once.
pub struct CoreStreams {
    env: Env,
    live: Arc<Live>,
    identities: Arc<Identities>,
    named: watch::Sender<()>,
    opened: Box<dyn Fn(&ThreadId) + Send + Sync>,
    unchanged_resend: std::time::Duration,
}

/// What a request cannot be answered with.
enum Failure {
    Payload(String),
    Declared(Exit),
}

fn decoded<T: DeserializeOwned>(payload: &str) -> Result<T, Failure> {
    serde_json::from_str(payload).map_err(|error| Failure::Payload(error.to_string()))
}

fn cause(error: &Error) -> Value {
    serde_json::json!({ "name": error.tag(), "message": error.to_string() })
}

impl CoreStreams {
    /// The tags [`Service::call`] answers. The server forwards exactly these.
    pub const METHODS: &[&str] = &[
        SUBSCRIBE_SHELL,
        SUBSCRIBE_THREAD,
        SUBSCRIBE_COMMAND_OUTPUT,
        SUBSCRIBE_PROMPT_SUGGESTION,
        SUBSCRIBE_ATTENTION,
        GET_THREAD_PROJECTION,
        GET_TURN_ITEM,
        SEARCH_THREADS,
        SEARCH_THREAD,
        SEARCH_THREAD_STREAM,
        GET_OLDER_SETTLED,
        GET_ARCHIVED_SHELL,
        GET_THREAD_FAMILY,
        GET_THREAD_TITLES,
        GET_THREAD_LINK_METADATA,
    ];

    #[must_use]
    pub fn new(env: Env, live: Arc<Live>) -> Self {
        Self {
            env,
            live,
            identities: Arc::new(|_: &str| None),
            named: watch::Sender::new(()),
            opened: Box::new(|_: &ThreadId| ()),
            unchanged_resend: shell::UNCHANGED_RESEND,
        }
    }

    /// A shell subscription never tells an unchanged row again, however long it runs.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn without_unchanged_resend(mut self) -> Self {
        self.unchanged_resend = std::time::Duration::MAX;
        self
    }

    /// How project rows learn which repository a folder belongs to. Called while the database is
    /// read, so it answers from memory.
    #[must_use]
    pub fn with_repository_identities(
        mut self,
        identities: impl Fn(&str) -> Option<vanish_contracts::RepositoryIdentity>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.identities = Arc::new(identities);
        self
    }

    /// Told whenever a client opens a thread.
    #[must_use]
    pub fn with_opened(mut self, opened: impl Fn(&ThreadId) + Send + Sync + 'static) -> Self {
        self.opened = Box::new(opened);
        self
    }

    /// Other repositories are known now: open shells get their projects again.
    pub fn identities_changed(&self) {
        self.named.send_replace(());
    }

    fn projection_exit(&self, thread_id: &ThreadId, message: String, error: &Error) -> Exit {
        Exit::fail(&ProjectionError {
            tag: lit::OrchestrationV2GetThreadProjectionError,
            thread_id: thread_id.clone(),
            message,
            cause: Some(cause(error)),
        })
    }

    async fn thread<O: Outlet>(&self, payload: &str, out: &mut O) -> Result<Exit, Failure> {
        let input: vanish_contracts::OrchestrationV2SubscribeThreadInput = decoded(payload)?;
        let thread_id = input.thread_id.clone();
        let _viewing = self.live.view(&thread_id);
        (self.opened)(&thread_id);
        match thread::subscribe(&self.env.store, input, out).await {
            Ok(()) | Err(Stop::Gone) => Ok(Exit::void()),
            Err(stop) => {
                let (message, error) = match stop {
                    Stop::Failed(error) => (
                        format!("Failed to load orchestration V2 thread {thread_id}"),
                        error,
                    ),
                    _ => (
                        format!("Failed while streaming orchestration V2 thread {thread_id}"),
                        Error::DomainEventStream,
                    ),
                };
                Ok(self.projection_exit(&thread_id, message, &error))
            }
        }
    }

    async fn shell<O: Outlet>(&self, payload: &str, out: &mut O) -> Result<Exit, Failure> {
        let input = decoded(payload)?;
        let identities = Arc::clone(&self.identities);
        match shell::subscribe(
            &self.env.store,
            identities,
            self.named.subscribe(),
            input,
            self.unchanged_resend,
            out,
        )
        .await
        {
            Ok(()) | Err(Stop::Gone) => Ok(Exit::void()),
            Err(stop) => {
                let error = match stop {
                    Stop::Failed(error) => error,
                    _ => Error::DomainEventStream,
                };
                Ok(Exit::fail(&ShellError {
                    tag: lit::OrchestrationV2GetShellSnapshotError,
                    message: "Failed while streaming the orchestration V2 shell".to_owned(),
                    cause: Some(cause(&error)),
                }))
            }
        }
    }

    async fn attention<O: Outlet>(&self, payload: &str, out: &mut O) -> Result<Exit, Failure> {
        let input: crate::model::AttentionInput = decoded(payload)?;
        match attention::subscribe(&self.env.store, input, out).await {
            Ok(()) | Err(Stop::Gone) => Ok(Exit::void()),
            Err(stop) => {
                let error = match stop {
                    Stop::Failed(error) => error,
                    _ => Error::DomainEventStream,
                };
                Ok(Exit::fail(&ShellError {
                    tag: lit::OrchestrationV2GetShellSnapshotError,
                    message: "Failed while streaming attention".to_owned(),
                    cause: Some(cause(&error)),
                }))
            }
        }
    }

    async fn command_output<O: Outlet>(&self, payload: &str, out: &mut O) -> Result<Exit, Failure> {
        let input: vanish_contracts::OrchestrationV2SubscribeCommandOutputInput = decoded(payload)?;
        let failed = |message: &str, error: Option<Value>| {
            Exit::fail(&CommandOutputError {
                tag: lit::OrchestrationV2CommandOutputError,
                thread_id: input.thread_id.clone(),
                message: message.to_owned(),
                cause: error,
            })
        };
        let ended = output::command(
            &self.env.store,
            &self.live,
            input.thread_id.clone(),
            input.item_id.clone(),
            out,
        )
        .await;
        Ok(match ended {
            Ok(Ok(())) | Err(Stop::Gone) => Exit::void(),
            Ok(Err(output::NoSuchCommand)) => failed("No such command.", None),
            Err(Stop::Behind) => failed("Lost the thread's event stream.", None),
            Err(Stop::Failed(error)) => {
                failed("Failed to read command output.", Some(cause(&error)))
            }
        })
    }

    async fn read<T, F>(&self, work: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&vanish_db::rusqlite::Connection) -> Result<T, Error> + Send + 'static,
    {
        self.env.store.read(work).await
    }

    /// A method that answers once.
    async fn answer(&self, tag: &str, payload: &str) -> Result<Exit, Failure> {
        let shell_failure = |message: &str, error: &Error| {
            Failure::Declared(Exit::fail(&ShellError {
                tag: lit::OrchestrationV2GetShellSnapshotError,
                message: message.to_owned(),
                cause: Some(cause(error)),
            }))
        };
        match tag {
            GET_THREAD_PROJECTION => {
                let input: vanish_contracts::OrchestrationV2GetThreadProjectionInput =
                    decoded(payload)?;
                let thread_id = input.thread_id.clone();
                let found = self.read(move |conn| unary::projection(conn, &input)).await;
                Ok(match found {
                    Ok(value) => Exit::success(&value),
                    Err(error) => self.projection_exit(
                        &thread_id,
                        format!("Failed to load orchestration V2 thread {thread_id}"),
                        &error,
                    ),
                })
            }
            GET_TURN_ITEM => {
                let input: vanish_contracts::OrchestrationV2GetTurnItemInput = decoded(payload)?;
                let thread_id = input.thread_id.clone();
                let live = Arc::clone(&self.live);
                let found = self
                    .read(move |conn| unary::turn_item(conn, &live, &input))
                    .await;
                Ok(match found {
                    Ok(value) => Exit::success(&value),
                    Err(error) => {
                        let message = "Failed to load turn item".to_owned();
                        self.projection_exit(&thread_id, message, &error)
                    }
                })
            }
            SEARCH_THREADS => {
                let input: vanish_contracts::OrchestrationV2SearchThreadsInput = decoded(payload)?;
                // Older settled threads are never left out of the shell, so their rows are
                // not asked for again.
                let found = if input.titles_only == Some(true) {
                    Ok(SearchThreadsResult {
                        matches: Vec::new(),
                        snapshot_sequence: None,
                        threads: None,
                    })
                } else {
                    let limit = input.limit.unwrap_or(50).min(200);
                    let limit = usize::try_from(limit).unwrap_or(50);
                    self.read(move |conn| {
                        let projects = input.project_ids.as_deref();
                        crate::read::search_threads(conn, &input.query, limit, projects)
                    })
                    .await
                };
                found.map(|found| Exit::success(&found)).map_err(|error| {
                    Failure::Declared(Exit::fail(&SearchThreadsError {
                        tag: lit::OrchestrationSearchThreadsError,
                        message: "Failed to search threads".to_owned(),
                        cause: Some(cause(&error)),
                    }))
                })
            }
            SEARCH_THREAD | SEARCH_THREAD_STREAM => {
                let input: vanish_contracts::OrchestrationV2SearchThreadInput = decoded(payload)?;
                self.read(move |conn| crate::read::search_thread(conn, &input))
                    .await
                    .map(|found| Exit::success(&found))
                    .map_err(|error| {
                        Failure::Declared(Exit::fail(&FindError {
                            tag: lit::OrchestrationV2SearchThreadError,
                            cause: cause(&error),
                        }))
                    })
            }
            GET_OLDER_SETTLED => {
                let input: vanish_contracts::OrchestrationV2GetOlderSettledThreadsInput =
                    decoded(payload)?;
                let before: vanish_contracts::DateTimeUtc =
                    serde_json::from_value(Value::from(input.before.settled_at.as_str()))
                        .map_err(|error| Failure::Payload(error.to_string()))?;
                let limit = usize::try_from(input.limit).unwrap_or(usize::MAX).min(500);
                let (compact, intern) = (
                    input.compact_shell == Some(true),
                    input.compact_ids == Some(true),
                );
                self.read(move |conn| {
                    unary::older_settled(
                        conn,
                        before,
                        input.before.thread_id.as_ref(),
                        input.project_ids.as_deref(),
                        limit,
                    )
                })
                .await
                .map(|page| Exit::success(&unary::older_settled_flags(page, compact, intern)))
                .map_err(|error| shell_failure("Failed to load older settled threads", &error))
            }
            GET_ARCHIVED_SHELL => {
                let input: vanish_contracts::OrchestrationV2GetArchivedShellSnapshotInput =
                    decoded(payload)?;
                let identities = Arc::clone(&self.identities);
                self.read(move |conn| unary::archived(conn, &*identities))
                    .await
                    .map(|mut found| {
                        found.compact_shell =
                            (input.compact_shell == Some(true)).then_some(lit::True);
                        found.id_table = (input.compact_ids == Some(true)).then_some(lit::True);
                        Exit::success(&found)
                    })
                    .map_err(|error| shell_failure("Failed to load archived threads", &error))
            }
            GET_THREAD_FAMILY => {
                let input: vanish_contracts::OrchestrationV2GetThreadFamilyInput =
                    decoded(payload)?;
                let thread_id = input.thread_id.clone();
                self.read(move |conn| unary::family(conn, &thread_id))
                    .await
                    .map(|mut found| {
                        found.compact_shell =
                            (input.compact_shell == Some(true)).then_some(lit::True);
                        found.id_table = (input.compact_ids == Some(true)).then_some(lit::True);
                        Exit::success(&found)
                    })
                    .map_err(|error| shell_failure("Failed to load the thread family", &error))
            }
            GET_THREAD_TITLES => {
                let input: vanish_contracts::OrchestrationV2GetThreadTitlesInput =
                    decoded(payload)?;
                self.read(move |conn| unary::link_metadata(conn, &input.thread_ids))
                    .await
                    .map(|found| {
                        let titles: indexmap::IndexMap<_, _> = found
                            .into_iter()
                            .map(|(id, thread)| (id, thread.title))
                            .collect();
                        Exit::success(&titles)
                    })
                    .map_err(|error| shell_failure("Failed to load thread titles", &error))
            }
            GET_THREAD_LINK_METADATA => {
                let input: vanish_contracts::OrchestrationV2GetThreadTitlesInput =
                    decoded(payload)?;
                self.read(move |conn| unary::link_metadata(conn, &input.thread_ids))
                    .await
                    .map(|found| Exit::success(&found))
                    .map_err(|error| shell_failure("Failed to load thread link metadata", &error))
            }
            other => Err(Failure::Payload(format!("Unknown request tag: {other}"))),
        }
    }

    /// One request, with its stream values sent to `out`.
    async fn respond<O: Outlet>(&self, tag: &str, payload: &str, out: &mut O) -> Exit {
        let answered = match tag {
            SUBSCRIBE_THREAD => self.thread(payload, out).await,
            SUBSCRIBE_SHELL => self.shell(payload, out).await,
            SUBSCRIBE_ATTENTION => self.attention(payload, out).await,
            SUBSCRIBE_COMMAND_OUTPUT => self.command_output(payload, out).await,
            SUBSCRIBE_PROMPT_SUGGESTION => {
                match decoded::<vanish_contracts::OrchestrationV2SubscribePromptSuggestionInput>(
                    payload,
                ) {
                    Ok(input) => {
                        // It only ends with the connection.
                        let _ = output::suggestion(&self.live, input.thread_id, out).await;
                        Ok(Exit::void())
                    }
                    Err(failure) => Err(failure),
                }
            }
            SEARCH_THREAD_STREAM => match self.answer(tag, payload).await {
                Ok(Exit::Success { value }) => {
                    let _ = out.send(&[value]).await;
                    Ok(Exit::void())
                }
                other => other,
            },
            _ => self.answer(tag, payload).await,
        };
        match answered {
            Ok(exit) | Err(Failure::Declared(exit)) => exit,
            Err(Failure::Payload(message)) => Exit::die(message),
        }
    }
}

impl Service for CoreStreams {
    fn pacing(&self, tag: &str) -> Pacing {
        match tag {
            SUBSCRIBE_SHELL | SUBSCRIBE_THREAD => Pacing::Pipelined,
            _ => Pacing::Standard,
        }
    }

    async fn call(self: Arc<Self>, request: Request, mut sink: Sink) -> Exit {
        self.respond(&request.tag, request.payload.get(), &mut sink)
            .await
    }
}

/// What a test reads from a stream, as the recordings do.
#[cfg(feature = "testing")]
pub mod testing {
    use std::sync::Arc;

    use tokio::sync::mpsc;
    use vanish_rpc::{Disconnected, Exit, Json};

    use super::{CoreStreams, Outlet};

    struct Collect(mpsc::UnboundedSender<Json>);

    impl Outlet for Collect {
        async fn send(&mut self, values: &[Json]) -> Result<(), Disconnected> {
            for value in values {
                self.0.send(value.clone()).map_err(|_| Disconnected)?;
            }
            Ok(())
        }
    }

    /// Runs one request. Its values arrive on the receiver; aborting the handle ends it.
    pub fn call(
        streams: Arc<CoreStreams>,
        tag: &str,
        payload: &serde_json::Value,
    ) -> (tokio::task::JoinHandle<Exit>, mpsc::UnboundedReceiver<Json>) {
        let (sender, receiver) = mpsc::unbounded_channel();
        let (tag, payload) = (tag.to_owned(), payload.to_string());
        let task = tokio::spawn(async move {
            let mut out = Collect(sender);
            streams.respond(&tag, &payload, &mut out).await
        });
        (task, receiver)
    }
}
