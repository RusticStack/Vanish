//! Following one server's chat list.

use std::rc::Rc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;
use vanish_contracts::{OrchestrationV2ShellStreamItem as Item, Rpc, methods};
use vanish_rpc::{Acks, CallError};

use crate::core::{CommandSession, Core, Session};
use crate::errors::refusal;
use crate::later;
use crate::mode::{Mode, while_wanted};
use crate::shell::Applied;
use crate::{ServerKey, SyncStatus};

const SYNC_ERROR: &str = "Could not synchronize environment data.";
/// A list that does not say it is complete by then is asked for again.
const WATCHDOG: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_millis(250);
const MAX_RETRY: Duration = Duration::from_secs(30);

pub(crate) type Sessions = watch::Receiver<Option<Rc<Session>>>;

/// The first session newer than `after`; `None` once the server is removed.
pub(crate) async fn session_after(sessions: &mut Sessions, after: u64) -> Option<Rc<Session>> {
    let found = sessions
        .wait_for(|session| session.as_ref().is_some_and(|s| s.generation > after))
        .await
        .ok()?;
    found.clone()
}

pub(crate) fn retry_delay(failures: u32) -> Duration {
    RETRY.saturating_mul(1 << failures.min(10)).min(MAX_RETRY)
}

enum Outcome {
    Resubscribe,
    SessionEnded,
    Failed(String),
}

pub(crate) async fn run(core: Rc<Core>, key: ServerKey) {
    while_wanted(
        &core.mode,
        Mode::lists_live,
        || follow_sessions(&core, &key),
        || not_live(&core, &key),
    )
    .await;
}

/// The rows stay on screen, no longer confirmed.
fn not_live(core: &Core, key: &ServerKey) {
    core.with(|state| {
        if let Some((server, changes)) = state.server(key) {
            let status = if server.shell.held {
                SyncStatus::Cached
            } else {
                SyncStatus::Empty
            };
            server.shell.set_status(status, changes);
        }
    });
}

async fn follow_sessions(core: &Rc<Core>, key: &ServerKey) {
    let Some((mut sessions, resubscribe)) = core.with(|state| {
        let server = state.servers.get(key)?;
        Some((server.session.subscribe(), server.resubscribe.clone()))
    }) else {
        return;
    };
    let mut ended = 0;
    let mut failures = 0;
    loop {
        let Some(session) = session_after(&mut sessions, ended).await else {
            return;
        };
        // Registered before subscribing, so a wake during setup is not lost.
        let woken = resubscribe.notified();
        tokio::pin!(woken);
        woken.as_mut().enable();
        let outcome = tokio::select! {
            outcome = follow(core, key, &session) => outcome,
            () = &mut woken => Outcome::Resubscribe,
            changed = sessions.changed() => {
                if changed.is_err() {
                    return;
                }
                Outcome::SessionEnded
            }
        };
        core.with(|state| {
            if let Some(server) = state.servers.get(key)
                && server.is_current(&session)
            {
                server.unsynced(core.mode.borrow().lists_live());
            }
        });
        match outcome {
            Outcome::Resubscribe => failures = 0,
            Outcome::SessionEnded => {
                ended = session.generation;
                not_live(core, key);
            }
            Outcome::Failed(message) => {
                core.with(|state| {
                    if let Some((server, changes)) = state.server(key) {
                        server.shell.set_error(Some(message), changes);
                    }
                });
                tokio::select! {
                    () = tokio::time::sleep(retry_delay(failures)) => {}
                    () = resubscribe.notified() => {}
                    changed = sessions.changed() => if changed.is_err() { return },
                }
                failures += 1;
            }
        }
    }
}

async fn follow(core: &Rc<Core>, key: &ServerKey, session: &Rc<Session>) -> Outcome {
    let Some(after) = core.with(|state| {
        let (server, changes) = state.server(key)?;
        let config = server.config.as_deref();
        let version = config.map(|config| &config.environment.server_version);
        // Rows from disk are resumed only under the server that wrote them.
        let usable = server
            .shell
            .cached_version
            .as_ref()
            .is_none_or(|cached| Some(cached) == version);
        if server.shell.view.status != SyncStatus::Live {
            server.shell.set_status(SyncStatus::Synchronizing, changes);
        }
        Some((server.shell.held && usable).then_some(server.shell.view.sequence))
    }) else {
        return Outcome::SessionEnded;
    };
    let mut input = serde_json::json!({
        "requestCompletionMarker": true,
        "compactShell": true,
        "compactIds": true,
        "acceptShellDeltas": true,
    });
    if let Some(after) = after {
        input["afterSequence"] = after.into();
    }
    let subscribed = session
        .client
        .subscribe(
            methods::SubscribeShell::METHOD.name(),
            &input,
            Acks::Batched,
        )
        .await;
    let mut items = match subscribed {
        Ok(items) => items,
        Err(error) => return failed(&error),
    };
    // Dropped once the list is complete, so it wakes nothing later.
    let mut deadline = Some(Instant::now() + WATCHDOG);
    loop {
        let expired = async {
            match deadline {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending().await,
            }
        };
        let chunk = tokio::select! {
            chunk = items.next_chunk() => chunk,
            () = expired => return Outcome::Failed(SYNC_ERROR.to_owned()),
        };
        let chunk = match chunk {
            Some(Ok(chunk)) => chunk,
            Some(Err(error)) => return failed(&error),
            None => return Outcome::Failed(SYNC_ERROR.to_owned()),
        };
        for raw in chunk {
            let Ok(item) = vanish_contracts::json::from_str::<Item>(raw.get()) else {
                return Outcome::Failed(SYNC_ERROR.to_owned());
            };
            let marker = matches!(item, Item::Synchronized(_));
            let applied = core.with(|state| {
                let (server, changes) = state.server(key)?;
                if !core.mode.borrow().lists_live() || !server.is_current(session) {
                    return None;
                }
                if marker {
                    server.shell.cached_version = None;
                }
                let applied = server.shell.apply(item, changes);
                if marker && applied == Applied::Ok {
                    server
                        .commands
                        .send_replace(CommandSession::Ready(session.clone()));
                }
                server.shell.current_at = crate::time::now().epoch_millis();
                server.list_unsaved.notify_one();
                Some(applied)
            });
            match applied {
                None => return Outcome::SessionEnded,
                Some(Applied::NeedSnapshot) => return Outcome::Resubscribe,
                Some(Applied::Ok) if marker => {
                    deadline = None;
                    tokio::task::spawn_local(later::send(core.clone(), key.clone()));
                }
                Some(Applied::Ok) => {}
            }
        }
    }
}

fn failed(error: &CallError) -> Outcome {
    match error {
        CallError::Disconnected(_) => Outcome::SessionEnded,
        other => Outcome::Failed(
            refusal::<methods::SubscribeShell>(other)
                .map_or_else(|| SYNC_ERROR.to_owned(), |refusal| refusal.message),
        ),
    }
}
