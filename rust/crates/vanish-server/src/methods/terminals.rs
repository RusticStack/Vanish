//! `terminal.*`.

use std::sync::Arc;

use vanish_contracts::{
    self as wire, Empty, Never, ProviderInstanceId, TerminalAttachInput, TerminalClearInput,
    TerminalCloseInput, TerminalObserveInput, TerminalOpenError, TerminalOpenInput,
    TerminalResizeInput, TerminalWriteInput, ThreadId, methods as m,
};
use vanish_terminal::types::{self, Snapshot};
use vanish_terminal::{OutputStream, TerminalError};
use vanish_workspace::paths;

use crate::rpc::{Connection, End, Out, same};
use crate::server::Server;

fn cause(error: &dyn std::error::Error) -> serde_json::Value {
    error.to_string().into()
}

fn failure(error: TerminalError) -> TerminalOpenError {
    use TerminalOpenError as Wire;
    let provider = |id: &str| ProviderInstanceId::new(id);
    match error {
        TerminalError::CwdNotFound { cwd } => {
            Wire::TerminalCwdNotFoundError(wire::TerminalCwdNotFoundError {
                tag: Default::default(),
                cwd,
            })
        }
        TerminalError::CwdNotDirectory { cwd } => {
            Wire::TerminalCwdNotDirectoryError(wire::TerminalCwdNotDirectoryError {
                tag: Default::default(),
                cwd,
            })
        }
        TerminalError::CwdStat { cwd, source } => {
            Wire::TerminalCwdStatError(wire::TerminalCwdStatError {
                tag: Default::default(),
                cwd,
                cause: cause(&source),
            })
        }
        TerminalError::History {
            thread_id,
            terminal_id,
            source,
        } => Wire::TerminalHistoryError(wire::TerminalHistoryError {
            tag: Default::default(),
            operation: wire::TerminalHistoryErrorOperation::Read,
            thread_id,
            terminal_id,
            cause: Some(cause(&source)),
        }),
        TerminalError::SessionLookup {
            thread_id,
            terminal_id,
        } => lookup(thread_id, terminal_id),
        TerminalError::ProviderInstanceNotFound {
            provider_instance_id: id,
        } => match provider(&id) {
            Ok(provider_instance_id) => Wire::TerminalProviderInstanceNotFoundError(
                wire::TerminalProviderInstanceNotFoundError {
                    tag: Default::default(),
                    provider_instance_id,
                },
            ),
            Err(_) => lookup(String::new(), id),
        },
        TerminalError::ProviderEnvironment {
            provider_instance_id: id,
            source,
        } => match provider(&id) {
            Ok(provider_instance_id) => {
                Wire::TerminalProviderEnvironmentError(wire::TerminalProviderEnvironmentError {
                    tag: Default::default(),
                    provider_instance_id,
                    cause: cause(&*source),
                })
            }
            Err(_) => lookup(String::new(), id),
        },
        TerminalError::NotRunning {
            thread_id,
            terminal_id,
        } => Wire::TerminalNotRunningError(wire::TerminalNotRunningError {
            tag: Default::default(),
            thread_id,
            terminal_id,
        }),
        TerminalError::ProcessChanged => {
            Wire::TerminalProcessChangedError(wire::TerminalProcessChangedError {
                tag: Default::default(),
            })
        }
        TerminalError::Write {
            thread_id,
            terminal_id,
            pid,
            source,
        } => Wire::TerminalWriteError(wire::TerminalWriteError {
            tag: Default::default(),
            thread_id,
            terminal_id,
            terminal_pid: pid.into(),
            cause: cause(&source),
        }),
        TerminalError::Resize {
            thread_id,
            terminal_id,
            pid,
            cols,
            rows,
            source,
        } => Wire::TerminalResizeError(wire::TerminalResizeError {
            tag: Default::default(),
            thread_id,
            terminal_id,
            terminal_pid: pid.into(),
            cols: cols.into(),
            rows: rows.into(),
            cause: cause(&source),
        }),
    }
}

fn lookup(thread_id: String, terminal_id: String) -> TerminalOpenError {
    TerminalOpenError::TerminalSessionLookupError(wire::TerminalSessionLookupError {
        tag: Default::default(),
        thread_id,
        terminal_id,
    })
}

/// A checked input as the terminals' own type; the two are the same JSON.
macro_rules! converted {
    ($input:expr) => {
        same(&$input).map_err(|error| {
            tracing::warn!(%error, "refused a terminal request");
            lookup($input.thread_id.clone(), String::new())
        })
    };
}

/// The worktree of the thread, when the terminal opens inside it: its lease then covers the whole
/// worktree, and a missing one is brought back.
async fn worktree(server: &Server, thread: &str, cwd: Option<&str>) -> Option<Option<String>> {
    let thread = ThreadId::new(thread).ok()?;
    let thread = server.records.thread(&thread).await.ok().flatten()?;
    let worktree = thread.worktree_path?;
    let cwd = paths::absolute(cwd.unwrap_or(&worktree)).ok()?;
    paths::is_within(&worktree, &cwd).then_some(Some(worktree))
}

pub(super) async fn open(
    server: Arc<Server>,
    input: TerminalOpenInput,
) -> Result<Snapshot, TerminalOpenError> {
    let mut input: types::OpenInput = converted!(input)?;
    if let Some(found) = worktree(&server, &input.thread_id, Some(&input.cwd)).await {
        input.worktree_path = Some(found);
    }
    server.terminals.open(input).await.map_err(failure)
}

async fn forward<M: vanish_contracts::Rpc>(
    mut stream: OutputStream,
    out: &mut Out<M>,
) -> Result<(), End<TerminalOpenError>> {
    loop {
        let batch = stream
            .next()
            .await
            .map_err(|error| End::Failed(failure(error)))?;
        if batch.is_empty() {
            return Ok(());
        }
        out.send_all(&batch).await?;
    }
}

pub(super) async fn attach(
    connection: Arc<Connection>,
    input: TerminalAttachInput,
    mut out: Out<m::TerminalAttach>,
) -> Result<(), End<TerminalOpenError>> {
    let server = &connection.server;
    let mut input: types::AttachInput = converted!(input).map_err(End::Failed)?;
    let found = worktree(server, &input.observe.thread_id, input.cwd.as_deref()).await;
    if let Some(found) = found {
        input.worktree_path = Some(found);
    }
    let stream = server
        .terminals
        .attach(input, &connection.id)
        .await
        .map_err(|error| End::Failed(failure(error)))?;
    forward(stream, &mut out).await
}

pub(super) async fn observe(
    server: Arc<Server>,
    input: TerminalObserveInput,
    mut out: Out<m::TerminalObserve>,
) -> Result<(), End<TerminalOpenError>> {
    let input = converted!(input).map_err(End::Failed)?;
    let stream = server
        .terminals
        .observe(input)
        .await
        .map_err(|error| End::Failed(failure(error)))?;
    forward(stream, &mut out).await
}

pub(super) async fn write(
    connection: Arc<Connection>,
    input: TerminalWriteInput,
) -> Result<(), TerminalOpenError> {
    let input = converted!(input)?;
    let terminals = &connection.server.terminals;
    terminals
        .write(input, Some(&connection.id))
        .await
        .map_err(failure)
}

pub(super) async fn resize(
    connection: Arc<Connection>,
    input: TerminalResizeInput,
) -> Result<(), TerminalOpenError> {
    let input = converted!(input)?;
    let terminals = &connection.server.terminals;
    terminals
        .resize(input, Some(&connection.id))
        .await
        .map_err(failure)
}

pub(super) async fn clear(
    server: Arc<Server>,
    input: TerminalClearInput,
) -> Result<(), TerminalOpenError> {
    let input = converted!(input)?;
    server.terminals.clear(input).await.map_err(failure)
}

pub(super) async fn close(
    server: Arc<Server>,
    input: TerminalCloseInput,
) -> Result<(), TerminalOpenError> {
    let input = converted!(input)?;
    server.terminals.close(input).await;
    Ok(())
}

pub(super) async fn metadata(
    server: Arc<Server>,
    _: Empty,
    mut out: Out<m::SubscribeTerminalMetadata>,
) -> Result<(), End<Never>> {
    let mut events = server.terminals.subscribe_metadata();
    while let Some(event) = events.next().await {
        out.send(&event).await?;
    }
    Ok(())
}
