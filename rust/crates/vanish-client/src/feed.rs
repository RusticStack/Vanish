//! Every other subscription of the server, for whichever screen wants it.

use std::cell::Cell;
use std::rc::Rc;

use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::mpsc;
use vanish_contracts::Rpc;
use vanish_rpc::{Acks, CallError};

use crate::ServerKey;
use crate::activity::Watched;
use crate::core::{Core, Session};
use crate::errors::CommandError;
use crate::mode::{Mode, while_wanted};
use crate::shell_sync::{retry_delay, session_after};

/// Values waiting for the screen. When full the server is not acknowledged, so it pauses.
pub(crate) const BUFFER: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub enum FeedEvent<T> {
    Value(T),
    /// Subscribed again after a reconnect: the values that follow start over.
    Restarted,
    /// The feed ended with this error.
    Failed(CommandError),
}

pub(crate) async fn run<M: Rpc>(
    core: Rc<Core>,
    key: ServerKey,
    id: u64,
    input: Value,
    out: mpsc::Sender<FeedEvent<M::Output>>,
) where
    M::Output: DeserializeOwned,
{
    let _watched = Watched::by::<M>(&core, &key, &input);
    let subscribed = Cell::new(false);
    let work = || follow::<M>(&core, &key, id, &input, &out, &subscribed);
    while_wanted(&core.mode, Mode::is_foreground, work, || {}).await;
}

/// A stream that changes something: asked for once, on the connection there is now. It goes on
/// while the window is minimised, and a lost connection ends it instead of starting it again.
pub(crate) async fn once<M: Rpc>(
    core: Rc<Core>,
    key: ServerKey,
    id: u64,
    input: Value,
    out: mpsc::Sender<FeedEvent<M::Output>>,
) where
    M::Output: DeserializeOwned,
{
    let error = match crate::commands::current_session(&core, &key) {
        Err(error) => error,
        Ok(session) => {
            let new = Cell::new(false);
            if read::<M>(&core, id, &session, &input, &out, &new).await {
                return;
            }
            CommandError::ConnectionLost
        }
    };
    let _ = out.send(FeedEvent::Failed(error)).await;
    notify(&core, id);
}

async fn follow<M: Rpc>(
    core: &Core,
    key: &ServerKey,
    id: u64,
    input: &Value,
    out: &mpsc::Sender<FeedEvent<M::Output>>,
    subscribed: &Cell<bool>,
) where
    M::Output: DeserializeOwned,
{
    let Some(mut sessions) = core.with(|state| Some(state.servers.get(key)?.session.subscribe()))
    else {
        return;
    };
    let mut ended = 0;
    let mut failures = 0;
    loop {
        let Some(session) = session_after(&mut sessions, ended).await else {
            return;
        };
        ended = session.generation;
        let over = tokio::select! {
            over = read::<M>(core, id, &session, input, out, subscribed) => over,
            changed = sessions.changed() => {
                if changed.is_err() {
                    return;
                }
                false
            }
        };
        if over {
            return;
        }
        tokio::time::sleep(retry_delay(failures)).await;
        failures += 1;
    }
}

fn notify(core: &Core, id: u64) {
    core.with(|state| {
        state.changes.feeds.insert(id);
    });
}

/// Reads the feed of one session. True when the feed is over for good.
async fn read<M: Rpc>(
    core: &Core,
    id: u64,
    session: &Session,
    input: &Value,
    out: &mpsc::Sender<FeedEvent<M::Output>>,
    subscribed: &Cell<bool>,
) -> bool
where
    M::Output: DeserializeOwned,
{
    let stream = session
        .client
        .subscribe(M::METHOD.name(), input, Acks::Batched)
        .await;
    let error = match stream {
        Err(error) => error,
        Ok(mut values) => {
            if subscribed.get() && out.send(FeedEvent::Restarted).await.is_err() {
                return true;
            }
            subscribed.set(true);
            loop {
                let chunk = match values.next_chunk().await {
                    Some(Ok(chunk)) => chunk,
                    Some(Err(error)) => break error,
                    None => return true,
                };
                for raw in chunk {
                    let value = match vanish_contracts::json::from_str(raw.get()) {
                        Ok(value) => FeedEvent::Value(value),
                        Err(error) => {
                            FeedEvent::Failed(CommandError::Unreadable(error.to_string()))
                        }
                    };
                    let failed = matches!(value, FeedEvent::Failed(_));
                    // Notify before waiting for room, or a full feed would never drain.
                    if out.capacity() == 0 {
                        notify(core, id);
                    }
                    if out.send(value).await.is_err() {
                        return true;
                    }
                    if failed {
                        notify(core, id);
                        return true;
                    }
                }
                notify(core, id);
            }
        }
    };
    if matches!(error, CallError::Disconnected(_)) {
        return false;
    }
    let _ = out
        .send(FeedEvent::Failed(CommandError::from_call::<M>(&error)))
        .await;
    notify(core, id);
    true
}
