//! What the user settled or snoozed while a computer was away. The list shows it at once; the
//! server hears of it when the list is live again, unless the thread went on without the user.

use std::path::PathBuf;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use vanish_contracts::{DateTimeUtc, methods};

use crate::commands::{self, Receipt};
use crate::core::{Core, Server, Session, State};
use crate::errors::CommandError;
use crate::shell::ThreadShell;
use crate::{ChatKey, Id, ServerKey, SyncStatus, ThreadCommand};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Wish {
    Settle,
    Snooze(DateTimeUtc),
}

impl Wish {
    const fn of(command: &ThreadCommand) -> Option<Self> {
        match command {
            ThreadCommand::Settle => Some(Self::Settle),
            ThreadCommand::Snooze { until } => Some(Self::Snooze(*until)),
            _ => None,
        }
    }

    const fn is_undone_by(self, command: &ThreadCommand) -> bool {
        matches!(
            (self, command),
            (Self::Settle, ThreadCommand::Unsettle { .. })
                | (Self::Snooze(_), ThreadCommand::Unsnooze)
        )
    }

    const fn command(self) -> ThreadCommand {
        match self {
            Self::Settle => ThreadCommand::Settle,
            Self::Snooze(until) => ThreadCommand::Snooze { until },
        }
    }
}

/// One wish for one thread. The id survives disposal of every cached list and chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Later {
    /// Sent with the wish: the server takes each id once.
    command: String,
    thread: String,
    wish: Wish,
    at: DateTimeUtc,
    /// What the user saw of the thread.
    seen: String,
    /// The server may have heard of it.
    tried: bool,
    /// Shows it in the list.
    #[serde(skip)]
    token: u64,
}

fn path(core: &Core, key: &ServerKey) -> Option<PathBuf> {
    let dir = core.settings.state_dir.as_ref()?;
    Some(dir.join(format!("s-{}.json", crate::http::encode(key.as_str()))))
}

/// Even an empty list supersedes an old cache. On a read error leave the file for recovery.
pub(crate) async fn load(core: &Core, key: &ServerKey) -> Result<Option<Vec<Later>>, String> {
    let Some(path) = path(core, key) else {
        return Ok(None);
    };
    let guard = core.pending_writer.clone().lock_owned().await;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        match std::fs::read_to_string(path) {
            Ok(text) => vanish_contracts::json::from_str(&text)
                .map(Some)
                .map_err(|error| error.to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

/// A command is acknowledged as kept only after this revision is on disk. A cancelled
/// waiter cannot release the guard while its blocking write can still replace the file.
pub(crate) async fn save(core: &Core, key: &ServerKey) -> Result<(), CommandError> {
    let Some(path) = path(core, key) else {
        return Ok(());
    };
    if !core.with(|state| {
        state
            .servers
            .get(key)
            .is_some_and(|server| server.later_dirty)
    }) {
        return Ok(());
    }
    let guard = core.pending_writer.clone().lock_owned().await;
    let pending = core.with(|state| {
        let server = state.servers.get(key)?;
        server
            .later_dirty
            .then(|| (server.later.clone(), server.later_error.clone()))
    });
    let Some((pending, error)) = pending else {
        return Ok(());
    };
    let unsaved = |why: String| {
        CommandError::Unreadable(format!(
            "Could not save your offline changes. Keep Vanish open and try again. {why}"
        ))
    };
    if let Some(error) = error {
        return Err(unsaved(error));
    }
    let written = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let bytes = serde_json::to_vec(&pending).map_err(std::io::Error::other)?;
        crate::cache::replace(&path, &bytes, true)?;
        Ok::<_, std::io::Error>(pending)
    })
    .await
    .map_err(|error| unsaved(error.to_string()))?
    .map_err(|error| unsaved(error.to_string()))?;
    core.with(|state| {
        if let Some(server) = state.servers.get_mut(key)
            && server.later == written
        {
            server.later_dirty = false;
        }
    });
    Ok(())
}

/// The thread's work and every decision about its place. A new title or a visit changes neither.
fn seen(row: &ThreadShell) -> String {
    serde_json::json!([
        row.latest_run_id,
        row.status,
        row.item_count,
        row.pending_runtime_request
            .as_ref()
            .map(|request| &request.id),
        row.settled_override,
        row.settled_at,
        row.unsettled_at.flatten(),
        row.snoozed_until.flatten(),
        row.snoozed_at.flatten(),
        row.pinned_at.flatten(),
        row.pin_order_key.as_ref().and_then(Option::as_ref),
        row.active_order_key.as_ref().and_then(Option::as_ref),
    ])
    .to_string()
}

const fn unheard(error: &CommandError) -> bool {
    matches!(
        error,
        CommandError::NotConnected(_) | CommandError::ConnectionLost
    )
}

impl Server {
    fn drop_later(&mut self, at: usize) -> Later {
        self.later_dirty = true;
        self.later.remove(at)
    }

    /// Shows what the last run of the app still had to send.
    pub fn restore_later(&mut self, later: Vec<Later>, changes: &mut crate::ServerChanges) {
        self.later = later;
        for later in &mut self.later {
            if let Some(edit) = later.wish.command().optimistic() {
                let thread = Id::from(later.thread.as_str());
                later.token = self.shell.show_since(&thread, edit, later.at, changes);
            }
        }
    }
}

/// Takes back a wish that `command` is the opposite of. True when no server ever heard of it.
pub(crate) fn take_back(core: &Core, chat: &ChatKey, command: &ThreadCommand) -> bool {
    core.with(|state| {
        let (server, changes) = state.server(&chat.server)?;
        let at = server
            .later
            .iter()
            .position(|later| *later.thread == *chat.thread && later.wish.is_undone_by(command))?;
        let later = server.drop_later(at);
        server.shell.revert(later.token, changes);
        Some(!later.tried)
    })
    .unwrap_or(false)
}

/// What became of a command on a thread, once it was sent or could not be. `taken_back` is the
/// answer of [`take_back`].
pub(crate) fn outcome(
    core: &Rc<Core>,
    chat: &ChatKey,
    command: &ThreadCommand,
    id: &str,
    taken_back: bool,
    sent: Result<Receipt, CommandError>,
) -> Result<Receipt, CommandError> {
    let error = match sent {
        Err(error) if unheard(&error) => error,
        sent => {
            // The server has a newer decision than the one that waits.
            if sent.is_ok() && decides(command) {
                core.with(|state| forget(state, chat));
            }
            return sent;
        }
    };
    let kept = core.with(|state| {
        if taken_back {
            let sequence = state.servers.get(&chat.server)?.shell.view.sequence;
            return Some(Receipt {
                sequence,
                cancelled: true,
            });
        }
        let tried = error == CommandError::ConnectionLost;
        keep(state, chat, command, id, tried)
    });
    let live = core.with(|state| {
        let server = state.servers.get(&chat.server)?;
        Some(server.shell.view.status == SyncStatus::Live)
    });
    if kept.is_some() && live == Some(true) {
        tokio::task::spawn_local(send(core.clone(), chat.server.clone()));
    }
    kept.ok_or(error)
}

pub(crate) const fn decides(command: &ThreadCommand) -> bool {
    matches!(
        command,
        ThreadCommand::Settle
            | ThreadCommand::Unsettle { .. }
            | ThreadCommand::Snooze { .. }
            | ThreadCommand::Unsnooze
    )
}

fn forget(state: &mut State, chat: &ChatKey) {
    if let Some((server, changes)) = state.server(&chat.server)
        && let Some(at) = position(server, &chat.thread)
    {
        let later = server.drop_later(at);
        server.shell.revert(later.token, changes);
    }
}

fn position(server: &Server, thread: &str) -> Option<usize> {
    server.later.iter().position(|later| later.thread == thread)
}

/// `None` when the server has to be asked: the thread works, or the wish changes nothing.
fn keep(
    state: &mut State,
    chat: &ChatKey,
    command: &ThreadCommand,
    id: &str,
    tried: bool,
) -> Option<Receipt> {
    let (server, changes) = state.server(&chat.server)?;
    let sequence = server.shell.view.sequence;
    let before = position(server, &chat.thread);
    let kept = Receipt {
        sequence,
        cancelled: false,
    };
    let Some(wish) = Wish::of(command) else {
        // The news that a thread woke goes with it.
        let visit = matches!(command, ThreadCommand::Visit { .. });
        return (visit && before.is_some()).then_some(kept);
    };
    let at = crate::time::now();
    let edit = command.optimistic()?;
    let row = server.shell.base().get(&chat.thread)?;
    if !edit.changes(row, at) {
        return None;
    }
    let seen = seen(row);
    let before = match before {
        // A settled thread stays settled.
        Some(before) if server.later[before].wish == Wish::Settle && wish != Wish::Settle => {
            return None;
        }
        Some(before) => {
            let before = server.drop_later(before);
            server.shell.revert(before.token, changes);
            Some(before)
        }
        None => None,
    };
    let token = server.shell.show_since(&chat.thread, edit, at, changes);
    server.later.push(Later {
        command: id.to_owned(),
        thread: chat.thread.to_string(),
        wish,
        at,
        seen,
        tried: tried || before.is_some_and(|before| before.tried),
        token,
    });
    server.later_dirty = true;
    Some(kept)
}

/// The list is live again: sends what waited for it.
pub(crate) async fn send(core: Rc<Core>, key: ServerKey) {
    let waiting = core.with(|state| {
        let server = state.servers.get(&key)?;
        let of = |later: &Later| (later.command.clone(), later.thread.clone());
        Some(server.later.iter().map(of).collect::<Vec<_>>())
    });
    for (id, thread) in waiting.unwrap_or_default() {
        let chat = ChatKey::new(key.clone(), thread);
        let Some(lane) = commands::lane(&core, &chat) else {
            return;
        };
        let _turn = lane.lock().await;
        // Looked up in the lane: the user may have taken it back by now.
        let next = core.with(|state| next(state, &chat, &id));
        // Record that the server might see this id before putting it on the wire.
        if let Err(error) = save(&core, &key).await {
            eprintln!("vanish-client: {error}");
            return;
        }
        let Some((session, command)) = next else {
            continue;
        };
        let wire = command.wire(&chat.thread, &id);
        let sent = commands::request::<methods::DispatchCommand>(&core, &key, session, &wire, true)
            .await
            .and_then(|answer| commands::receipt(&answer));
        if sent.as_ref().is_err_and(unheard) {
            return;
        }
        core.with(|state| {
            let (server, changes) = state.server(&key)?;
            let at = position(server, &chat.thread).filter(|at| server.later[*at].command == id)?;
            let later = server.drop_later(at);
            match sent {
                Ok(receipt) => server.shell.accept(later.token, receipt.sequence, changes),
                Err(_) => server.shell.revert(later.token, changes),
            }
            Some(())
        });
        if let Err(error) = save(&core, &key).await {
            eprintln!("vanish-client: {error}");
            return;
        }
    }
}

/// What to send for a wish. The server's rows win: one that no longer fits the thread is dropped.
fn next(state: &mut State, chat: &ChatKey, id: &str) -> Option<(Rc<Session>, ThreadCommand)> {
    let (server, changes) = state.server(&chat.server)?;
    let at = position(server, &chat.thread).filter(|at| server.later[*at].command == id)?;
    let row = server.shell.base().get(&chat.thread);
    let same = row.is_some_and(|row| seen(row) == server.later[at].seen);
    let due = match server.later[at].wish {
        Wish::Settle => true,
        Wish::Snooze(until) => until > crate::time::now(),
    };
    if !(same && due) {
        let later = server.drop_later(at);
        server.shell.revert(later.token, changes);
        return None;
    }
    let session = server.session.borrow().clone()?;
    server.later[at].tried = true;
    server.later_dirty = true;
    Some((session, server.later[at].wish.command()))
}
