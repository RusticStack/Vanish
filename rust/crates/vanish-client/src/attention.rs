//! What deserves a notification while nobody is looking: finished, failed, needs approval, asks
//! a question. The stream is `orchestration.subscribeAttention`; its types are here, not in
//! `vanish-contracts`.

use std::rc::Rc;

use serde::Deserialize;
use vanish_rpc::{Acks, CallError};

use crate::core::{Core, Server, Session};
use crate::mode::while_wanted;
use crate::shell_sync::session_after;
use crate::{Id, ServerKey};

pub(crate) const METHOD: &str = "orchestration.subscribeAttention";
const UNSUPPORTED: &str = "This server cannot send background notifications.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Attention {
    Finished,
    Failed,
    /// A run ended at a usage limit.
    Limited,
    Approval,
    Question,
    /// Answered or opened elsewhere: take down the notification `clears` names.
    Cleared,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub server: ServerKey,
    /// The server's event sequence; it orders notifications and never repeats.
    pub sequence: u64,
    pub thread: Id,
    pub title: String,
    pub attention: Attention,
    /// Plain text, at most a few lines.
    pub text: String,
    /// With [`Attention::Cleared`], the `sequence` of the notification it withdraws.
    pub clears: Option<u64>,
    /// The server this comes from when `server` only passes it on, such as an SSH server.
    pub origin: Option<String>,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Item {
    Attention {
        sequence: u64,
        thread_id: String,
        title: String,
        attention: Attention,
        text: String,
        #[serde(default)]
        clears: Option<u64>,
        #[serde(default)]
        origin: Option<String>,
        /// The environment id of that server.
        #[serde(default)]
        origin_id: Option<String>,
    },
    /// Older rows than the next one were already dropped by the server.
    Gap {
        sequence: u64,
    },
    Synchronized {
        sequence: u64,
    },
}

pub(crate) async fn run(core: Rc<Core>, key: ServerKey) {
    while_wanted(
        &core.attention,
        |wanted| *wanted,
        || follow_sessions(&core, &key),
        || {},
    )
    .await;
}

async fn follow_sessions(core: &Rc<Core>, key: &ServerKey) {
    let Some(mut sessions) = core.with(|state| Some(state.servers.get(key)?.session.subscribe()))
    else {
        return;
    };
    let mut ended = 0;
    // In front, what happened before is in the lists already.
    let mut from_now = core.mode.borrow().is_foreground();
    loop {
        let Some(session) = session_after(&mut sessions, ended).await else {
            return;
        };
        ended = session.generation;
        tokio::select! {
            () = follow_session(core, key, &session, &mut from_now) => {}
            changed = sessions.changed() => if changed.is_err() { return },
        }
    }
}

/// Keeps the stream of one session up.
async fn follow_session(core: &Rc<Core>, key: &ServerKey, session: &Session, from_now: &mut bool) {
    let mut failures = 0;
    while let Some(error) = follow(core, key, session, from_now).await {
        if matches!(error, CallError::Disconnected(_)) {
            break;
        }
        // Asking a server again for a method it does not have cannot help.
        if unknown_method(&error) {
            set_error(core, key, Some(UNSUPPORTED.to_owned()));
            break;
        }
        failures += 1;
        let mode = core.mode.borrow().clone();
        let pause = mode.quiet().cloned().unwrap_or_default();
        let Some(pause) = pause.retry_after(failures) else {
            break;
        };
        tokio::time::sleep(pause).await;
    }
}

pub(crate) fn unknown_method(error: &CallError) -> bool {
    matches!(error, CallError::Failed(causes) if causes.iter().any(|cause| {
        matches!(cause, vanish_rpc::Cause::Die { defect } if defect.get().contains("Unknown request tag"))
    }))
}

fn set_error(core: &Core, key: &ServerKey, error: Option<String>) {
    core.with(|state| {
        if let Some((server, changes)) = state.server(key)
            && server.notifications_error != error
        {
            server.notifications_error = error;
            changes.connection = true;
        }
    });
}

/// Reads the stream of one session until it ends; returns why it failed.
async fn follow(
    core: &Rc<Core>,
    key: &ServerKey,
    session: &Session,
    from_now: &mut bool,
) -> Option<CallError> {
    let cursor = core
        .with(|state| state.servers.get(key)?.attention_cursor)
        .filter(|_| !*from_now);
    let mut input = serde_json::json!({});
    if let Some(cursor) = cursor {
        input["afterSequence"] = cursor.into();
    }
    // A phone in the pocket: the server keeps to itself what the user sees at a computer.
    if core.mode.borrow().quiet().is_some() {
        input["whileAway"] = true.into();
    }
    let mut items = match session
        .client
        .subscribe(METHOD, &input, Acks::Batched)
        .await
    {
        Ok(items) => items,
        Err(error) => return Some(error),
    };
    loop {
        let chunk = match items.next_chunk().await? {
            Ok(chunk) => chunk,
            Err(error) => return Some(error),
        };
        // A final chunk can be ready in the same turn as a mode change. A parked
        // phone has nobody to show it to, so it must not advance the cursor.
        if !*core.attention.borrow()
            || !core.with(|state| {
                state
                    .servers
                    .get(key)
                    .is_some_and(|server| server.is_current(session))
            })
        {
            return None;
        }
        *from_now = false;
        set_error(core, key, None);
        core.with(|state| {
            let own: Vec<_> = state
                .servers
                .values()
                .filter_map(Server::environment_id)
                .collect();
            let Some(server) = state.servers.get_mut(key) else {
                return;
            };
            for raw in &chunk {
                // An item this version does not know is not a notification it can show.
                let Ok(item) = vanish_contracts::json::from_str::<Item>(raw.get()) else {
                    continue;
                };
                let seen = server.attention_cursor;
                let sequence = match item {
                    Item::Attention {
                        sequence,
                        thread_id,
                        title,
                        attention,
                        text,
                        clears,
                        origin,
                        origin_id,
                    } => {
                        // A server this app reaches itself has told it already.
                        let is_told = origin_id.is_some_and(|id| own.contains(&id));
                        if !is_told && seen.is_none_or(|seen| sequence > seen) {
                            state.changes.notify(Notification {
                                server: key.clone(),
                                sequence,
                                thread: thread_id.into(),
                                title,
                                attention,
                                text,
                                clears,
                                origin,
                            });
                        }
                        sequence
                    }
                    Item::Gap { sequence } | Item::Synchronized { sequence } => sequence,
                };
                server.attention_cursor = seen.max(Some(sequence));
            }
        });
        crate::cache::save_cursor(core, key).await;
    }
}
