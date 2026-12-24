//! Work of the composer on the client's own thread, and its answers.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::oneshot;
use vanish_contracts::{Rpc, methods};

use crate::client::{Client, submit};
use crate::commands;
use crate::core::Core;
use crate::{ChatKey, CommandError, ServerKey};

/// The answer to something the composer asked for, when it arrives.
pub struct Reply<T>(pub(super) oneshot::Receiver<Result<T, CommandError>>);

impl<T> Reply<T> {
    /// An answer that is known already.
    pub(crate) fn ready(result: Result<T, CommandError>) -> Self {
        let (send, receive) = oneshot::channel();
        // The receiver is right here.
        let _ = send.send(result);
        Self(receive)
    }
}

impl<T> Future for Reply<T> {
    type Output = Result<T, CommandError>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0)
            .poll(context)
            .map(|answer| answer.unwrap_or(Err(CommandError::Stopped)))
    }
}

/// Runs `work` on the client's thread. It runs to its end although nobody waits for it.
pub(crate) fn run<T, F>(
    client: &Client,
    work: impl FnOnce(Rc<Core>) -> F + Send + 'static,
) -> Reply<T>
where
    T: Send + 'static,
    F: Future<Output = Result<T, CommandError>> + 'static,
{
    let (send, receive) = oneshot::channel();
    let job = move |core: &Rc<Core>| {
        let core = core.clone();
        let work = work(core.clone());
        tokio::task::spawn_local(async move {
            let result = work.await;
            // Whoever reads a snapshot on hearing the outcome sees it.
            core.flush();
            let _ = send.send(result);
        });
    };
    submit(&client.jobs(), Box::new(job));
    Reply(receive)
}

fn unreadable(error: &impl ToString) -> CommandError {
    CommandError::Unreadable(error.to_string())
}

/// One request and its answer. `resend` only where the server takes the same input twice.
pub(crate) async fn call<M: Rpc>(
    core: &Core,
    server: &ServerKey,
    input: &Value,
    resend: bool,
) -> Result<M::Output, CommandError>
where
    M::Output: DeserializeOwned,
{
    let session = commands::current_session(core, server)?;
    let answer = commands::request::<M>(core, server, session, input, resend).await?;
    vanish_contracts::json::from_str(answer.get()).map_err(|error| unreadable(&error))
}

/// Sends a command that carries its own id, so that a lost connection cannot run it twice.
pub(crate) async fn dispatch(
    core: &Core,
    server: &ServerKey,
    command: &Value,
) -> Result<(), CommandError> {
    let session = commands::current_session(core, server)?;
    commands::request::<methods::DispatchCommand>(core, server, session, command, true)
        .await
        .map(drop)
}

/// Sends one such command for a chat.
pub(crate) fn send_command(client: &Client, chat: &ChatKey, command: Value) -> Reply<()> {
    let server = chat.server.clone();
    run(client, move |core| async move {
        dispatch(&core, &server, &command).await
    })
}
