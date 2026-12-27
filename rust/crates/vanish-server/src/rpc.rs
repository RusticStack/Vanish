//! Between `vanish-rpc`, which knows no types, and the methods, which know no JSON.

use std::fmt::Display;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::task::JoinHandle;
use vanish_contracts::{Method, Rpc, json};
use vanish_core::streams::CoreStreams;
use vanish_preview::ProfileReporter;
use vanish_rpc::{Exit, Pacing, Request, SendError, Service, Sink};

use crate::methods;
use crate::server::Server;

/// The methods for one socket.
pub(crate) struct Connection {
    pub(crate) server: Arc<Server>,
    /// Tells the windows that look at one terminal apart.
    pub(crate) id: String,
    /// Set once this window told which browser profiles it has.
    pub(crate) profiles: OnceLock<ProfileReporter>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.server.background.forget(&self.id);
        self.server.core.dispatcher.window_gone(&self.id);
        self.server.connected.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Service for Connection {
    fn pacing(&self, tag: &str) -> Pacing {
        match Method::from_name(tag) {
            Some(Method::TerminalAttach) => Pacing::Bytes,
            Some(Method::SubscribeServerConfig) => Pacing::Pipelined,
            _ => self.server.core.streams.pacing(tag),
        }
    }

    /// Where the last one has to be the one that stays. Not here: commands of a chat, which the
    /// client sends one after another, and a device's touches and keys, which have their own socket.
    fn keeps_order(&self, tag: &str) -> bool {
        matches!(
            Method::from_name(tag),
            Some(
                Method::TerminalWrite
                    | Method::TerminalResize
                    | Method::TerminalClear
                    | Method::PreviewResize
                    | Method::PreviewAdjust
                    | Method::PreviewClose
                    | Method::DeviceClose
                    | Method::ServerReportClientActivity
                    | Method::ServerUpdateSettings
                    | Method::ServerUpsertKeybinding
                    | Method::ServerRemoveKeybinding
            )
        )
    }

    async fn call(self: Arc<Self>, request: Request, sink: Sink) -> Exit {
        if CoreStreams::METHODS.iter().any(|tag| *tag == request.tag) {
            let streams = Arc::clone(&self.server.core.streams);
            if request.tag == Method::SubscribeShell.name() {
                self.server.repositories.look();
            }
            // Boxed, so that the other requests do not carry its state around.
            return Box::pin(streams.call(request, sink)).await;
        }
        match Method::from_name(&request.tag) {
            Some(method) => methods::call(self, method, request, sink).await,
            None => Exit::unknown_tag(&request.tag),
        }
    }
}

/// The answer to a method of the contracts that this server does not have.
pub(crate) fn not_available(method: Method) -> Exit {
    Exit::die(format!(
        "{} is not available yet in this version of the Vanish server.",
        method.name()
    ))
}

fn input<M: Rpc>(request: &Request) -> Result<M::Input, Exit> {
    json::from_str(request.payload.get()).map_err(|error| {
        tracing::warn!(method = M::METHOD.name(), %error, "refused a request");
        Exit::die(format!("Invalid input for {}: {error}", M::METHOD.name()))
    })
}

/// Answers a method that returns once. The answers are not bound to `M::Output` and `M::Error`,
/// because the crates have types of their own with the same JSON.
pub(crate) async fn unary<M, T, E, F, Fut>(request: Request, work: F) -> Exit
where
    M: Rpc,
    T: Serialize,
    E: Serialize + Display,
    F: FnOnce(M::Input) -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    let input = match input::<M>(&request) {
        Ok(input) => input,
        Err(refused) => return refused,
    };
    match work(input).await {
        Ok(output) => Exit::success(&output),
        Err(error) => {
            tracing::debug!(method = M::METHOD.name(), %error, "a request failed");
            Exit::fail(&error)
        }
    }
}

/// Where a streaming method puts its values.
pub(crate) struct Out<M> {
    sink: Sink,
    method: PhantomData<fn(M)>,
}

/// Nobody listens any more, or a value could not be written.
pub(crate) struct Lost(SendError);

/// Why a stream stopped early.
pub(crate) enum End<E> {
    Lost(Lost),
    Failed(E),
}

impl<E> From<Lost> for End<E> {
    fn from(lost: Lost) -> Self {
        Self::Lost(lost)
    }
}

impl<M: Rpc> Out<M> {
    pub(crate) async fn send<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Lost> {
        self.sink.send_item(value).await.map_err(Lost)
    }

    /// Sends several values as one chunk.
    pub(crate) async fn send_all<T: Serialize>(&mut self, values: &[T]) -> Result<(), Lost> {
        let values = values
            .iter()
            .map(serde_json::value::to_raw_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| Lost(error.into()))?;
        self.sink
            .send(&values)
            .await
            .map_err(|error| Lost(error.into()))
    }
}

/// Answers a method that streams.
pub(crate) async fn stream<M, E, F, Fut>(request: Request, sink: Sink, work: F) -> Exit
where
    M: Rpc,
    E: Serialize + Display,
    F: FnOnce(M::Input, Out<M>) -> Fut,
    Fut: Future<Output = Result<(), End<E>>>,
{
    let input = match input::<M>(&request) {
        Ok(input) => input,
        Err(refused) => return refused,
    };
    let out = Out {
        sink,
        method: PhantomData,
    };
    match work(input, out).await {
        Ok(()) => Exit::void(),
        Err(End::Failed(error)) => {
            tracing::debug!(method = M::METHOD.name(), %error, "a stream failed");
            Exit::fail(&error)
        }
        Err(End::Lost(Lost(error))) => Exit::die(error.to_string()),
    }
}

/// Reads a checked input as a crate's own type with the same JSON.
pub(crate) fn same<T: DeserializeOwned>(input: &impl Serialize) -> Result<T, serde_json::Error> {
    serde_json::from_value(serde_json::to_value(input)?)
}

/// Runs work that waits for disks or programs off the async threads.
pub(crate) async fn blocking<T, F>(work: F) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    joined(tokio::task::spawn_blocking(work)).await
}

pub(crate) async fn joined<T>(task: JoinHandle<T>) -> T {
    match task.await {
        Ok(value) => value,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        // Only when the server stops; the request ends with it.
        Err(_) => std::future::pending().await,
    }
}
