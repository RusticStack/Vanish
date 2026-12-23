//! Between `vanish-rpc`, which knows no types, and the methods, which know no JSON.

use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use serde::Serialize;
use vanish_contracts::{Method, Rpc, json};
use vanish_rpc::{Exit, Pacing, Request, SendError, Service, Sink};

use crate::methods;
use crate::server::Server;

/// The methods for one socket.
pub(crate) struct Connection {
    pub(crate) server: Arc<Server>,
    /// Tells the windows that look at one terminal apart.
    pub(crate) id: String,
}

impl Service for Connection {
    fn pacing(&self, tag: &str) -> Pacing {
        match Method::from_name(tag) {
            Some(Method::TerminalAttach | Method::TerminalObserve) => Pacing::Bytes,
            Some(
                Method::SubscribeServerConfig | Method::SubscribeShell | Method::SubscribeThread,
            ) => Pacing::Pipelined,
            _ => Pacing::Standard,
        }
    }

    async fn call(self: Arc<Self>, request: Request, sink: Sink) -> Exit {
        match Method::from_name(&request.tag) {
            Some(method) => methods::call(self, method, request, sink).await,
            None => Exit::unknown_tag(&request.tag),
        }
    }
}

/// The answer of a method that nothing implements yet.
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

/// Answers a method that returns once. The output is not bound to `M::Output`, because a few types
/// share one JSON.
pub(crate) async fn unary<M, T, F, Fut>(request: Request, work: F) -> Exit
where
    M: Rpc,
    T: Serialize,
    F: FnOnce(M::Input) -> Fut,
    Fut: Future<Output = Result<T, M::Error>>,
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

/// Why a stream stopped early.
pub(crate) enum End<E> {
    /// Nobody listens any more, or a value could not be written.
    Lost(SendError),
    Failed(E),
}

impl<M: Rpc> Out<M> {
    pub(crate) async fn send<T: Serialize + ?Sized>(
        &mut self,
        value: &T,
    ) -> Result<(), End<M::Error>> {
        self.sink.send_item(value).await.map_err(End::Lost)
    }

    /// Sends several values as one chunk.
    pub(crate) async fn send_all<T: Serialize>(
        &mut self,
        values: &[T],
    ) -> Result<(), End<M::Error>> {
        let values = values
            .iter()
            .map(serde_json::value::to_raw_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| End::Lost(error.into()))?;
        self.sink
            .send(&values)
            .await
            .map_err(|error| End::Lost(error.into()))
    }
}

/// Answers a method that streams.
pub(crate) async fn stream<M, F, Fut>(request: Request, sink: Sink, work: F) -> Exit
where
    M: Rpc,
    F: FnOnce(M::Input, Out<M>) -> Fut,
    Fut: Future<Output = Result<(), End<M::Error>>>,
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
        Err(End::Lost(error)) => Exit::die(error.to_string()),
    }
}

/// Runs work that waits for disks or programs off the async threads.
pub(crate) async fn blocking<T, F>(work: F) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(value) => value,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        // Only when the server stops; the request ends with it.
        Err(_) => std::future::pending().await,
    }
}
