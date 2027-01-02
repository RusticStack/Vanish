//! Opening a session: a process, and a thread loaded in it.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use tokio::sync::mpsc;
use vanish_codex::Thread;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderSession, OrchestrationV2ProviderThread,
};

use super::config::ServerNames;
use super::goals::RestartLoad;
use super::process::Process;
use super::records::{Load, permissions, thread_options};
use super::session::CodexSession;
use super::state::State;
use super::{CAPABILITIES, Shared};
use crate::ids;
use crate::model::{OpenSession, Opened, ProviderError, ProviderErrorKind, ProviderResult};
use crate::sessions::bridge::strong_ref;

/// Updates a session may hold before its reader is waited for.
const UPDATES: usize = 256;

const THREAD_IN_USE: &str = "This conversation is open in another Codex client, such as the Codex \
    app, the Codex CLI, or an IDE extension. Codex lets one client write to a conversation at a \
    time. Quit that client, then send your message again.";

/// The threads of delegated tasks, by their id.
const DELEGATED_TASK_THREAD: &str = "thread:delegated-task:";

/// What a session's thread was loaded with: what a reload has to change.
#[derive(Debug, Clone, Default)]
pub(super) struct LoadedConfig {
    /// The user's MCP servers the thread has overrides for.
    pub servers: HashSet<String>,
    pub background_compaction: bool,
    pub has_vanish_mcp: bool,
}

/// Keeps the process while a session opens in it, even with no session yet.
struct Opening(Arc<Process>);

impl Drop for Opening {
    fn drop(&mut self) {
        if self.0.opening.fetch_sub(1, Ordering::SeqCst) == 1
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let process = Arc::clone(&self.0);
            runtime.spawn(async move {
                // A gone process is closed already.
                let _ = process.with(State::close_if_idle).await;
            });
        }
    }
}

/// The running app-server, or a new one.
async fn process(shared: &Arc<Shared>) -> Result<Opening, vanish_codex::Error> {
    let mut slot = shared.process.lock().await;
    if let Some(process) = slot.as_ref().filter(|process| !process.is_gone()) {
        process.opening.fetch_add(1, Ordering::SeqCst);
        return Ok(Opening(Arc::clone(process)));
    }
    let process = Process::start(shared).await?;
    process.opening.fetch_add(1, Ordering::SeqCst);
    *slot = Some(Arc::clone(&process));
    Ok(Opening(process))
}

fn failed(
    kind: ProviderErrorKind,
    message: String,
    cause: &dyn std::fmt::Display,
) -> ProviderError {
    let mut error = ProviderError::new(kind, message);
    error.cause = Some(cause.to_string());
    error
}

/// A time Codex gives in Unix seconds.
pub(super) fn seconds(value: Option<i64>, fallback: DateTimeUtc) -> DateTimeUtc {
    value
        .and_then(|s| DateTimeUtc::from_epoch_millis(s.saturating_mul(1000)).ok())
        .unwrap_or(fallback)
}

pub(super) async fn open(shared: Arc<Shared>, request: OpenSession) -> ProviderResult<Opened> {
    let session_id = request.provider_session_id.clone();
    let open_failed = |cause: &dyn std::fmt::Display| {
        failed(
            ProviderErrorKind::OpenSession,
            format!(
                "Failed to open codex provider session {}.",
                session_id.as_str()
            ),
            cause,
        )
    };
    let opening = process(&shared).await.map_err(|e| open_failed(&e))?;
    let process = Arc::clone(&opening.0);
    let codex = process.codex().map_err(|e| open_failed(&e))?;
    if let Some(refusal) = codex.version().and_then(vanish_codex::broken_version) {
        return Err(open_failed(&refusal));
    }

    let policy = &request.runtime_policy;
    let mcp = shared.host.mcp_session(&request.thread_id).await;
    let config = codex.read_config(policy.cwd.as_deref()).await;
    let names = match &config {
        Ok(config) => ServerNames::read(&config.raw),
        Err(error) => {
            tracing::debug!(%error, "Codex config read failed");
            ServerNames::default()
        }
    };
    let models = shared.host.models();
    let background_compaction = shared.env.settings.settings().background_compaction_enabled;
    let mut options = thread_options(Load {
        thread_id: Some(request.thread_id.as_str()),
        mcp: mcp.as_ref(),
        names: &names,
        policy: Some(policy),
        selection: Some(&request.model_selection),
        models: &models,
        background_compaction,
    });
    let resumed = request.provider_thread.as_deref().and_then(|thread| {
        let native = thread.native_thread_ref.as_ref()?.native_id.clone()?;
        Some((thread, native))
    });
    let thread: Thread = if let Some((provider_thread, native)) = &resumed {
        if request.restart_continuation_run_id.is_some() {
            options.load_permissions = Some(permissions(policy));
        }
        // Another program may have the imported thread open: go on in a copy.
        let loaded = if request.fork_native_session {
            codex.fork_thread(native, None, &options).await
        } else {
            let resuming = process.resuming();
            let resumed = codex.resume_thread(native, &options).await;
            drop(resuming);
            resumed
        };
        loaded.map_err(|error| {
            let text = error.to_string();
            if text.contains("already has an active writer") {
                failed(
                    ProviderErrorKind::ThreadInUse,
                    THREAD_IN_USE.to_owned(),
                    &error,
                )
            } else {
                failed(
                    ProviderErrorKind::ResumeThread,
                    format!(
                        "Failed to resume codex provider thread {}.",
                        provider_thread.id.as_str()
                    ),
                    &error,
                )
            }
        })?
    } else {
        let delegated = request
            .thread_id
            .as_str()
            .starts_with(DELEGATED_TASK_THREAD);
        options.thread_source = Some(if delegated { "subagent" } else { "user" }.to_owned());
        codex.start_thread(&options).await.map_err(|error| {
            failed(
                ProviderErrorKind::EnsureThread,
                format!(
                    "Failed to ensure codex provider thread for app thread {}.",
                    request.thread_id.as_str()
                ),
                &error,
            )
        })?
    };

    let now = shared.env.clock.now();
    let driver = shared.driver.clone();
    let native_ref = strong_ref(&driver, &thread.id);
    let provider_thread = match resumed {
        Some((previous, _)) => {
            let mut provider_thread = previous.clone();
            provider_thread.provider_session_id = Some(session_id.clone());
            provider_thread.provider_instance_id = shared.config.instance_id.clone();
            provider_thread.status = vanish_contracts::OrchestrationV2ProviderThreadStatus::Idle;
            provider_thread.native_thread_ref = Some(native_ref);
            provider_thread.updated_at = seconds(thread.updated_at, now);
            provider_thread
        }
        None => record(json!({
            // A new conversation can already have a Vanish thread. Its first turn and the
            // attachment must use that same id even before Codex assigns a native id.
            "id": request.provider_thread.as_ref().map_or_else(
                || ids::provider_thread(&driver, None, &thread.id),
                |stored| stored.id.clone(),
            ),
            "driver": driver,
            "providerInstanceId": shared.config.instance_id,
            "providerSessionId": session_id,
            "appThreadId": request.thread_id,
            "ownerNodeId": null,
            "nativeThreadRef": native_ref,
            "nativeConversationHeadRef": null,
            "status": "idle",
            "firstRunOrdinal": null,
            "lastRunOrdinal": null,
            "handoffIds": [],
            "forkedFrom": null,
            "createdAt": seconds(thread.created_at, now),
            "updatedAt": seconds(thread.updated_at, now),
        }))
        .map_err(|e| open_failed(&e))?,
    };
    let cwd = policy.cwd.clone().unwrap_or_else(|| thread.cwd.clone());
    let provider_session: OrchestrationV2ProviderSession = record(json!({
        "id": session_id,
        "driver": driver,
        "providerInstanceId": shared.config.instance_id,
        "status": "ready",
        "cwd": cwd,
        "model": request.model_selection.model,
        "capabilities": &*CAPABILITIES,
        "createdAt": now,
        "updatedAt": now,
        "lastError": null,
    }))
    .map_err(|e| open_failed(&e))?;

    let (tx, updates) = mpsc::channel(UPDATES);
    let loaded = LoadedConfig {
        servers: names.all().iter().cloned().collect(),
        background_compaction,
        has_vanish_mcp: mcp.is_some(),
    };
    let restart = request
        .restart_continuation_run_id
        .clone()
        .map(|run_id| RestartLoad {
            run_id,
            ended: false,
        });
    let native_id = thread.id.clone();
    let thread_id = request.thread_id.clone();
    let records = (provider_thread.clone(), provider_session.clone());
    let reloaded = resumed.map(|_| thread.clone());
    let token = process
        .with(move |state| {
            let token = state.add_session(
                native_id.clone(),
                thread_id,
                records.0,
                records.1,
                loaded,
                tx,
            );
            if let Some(session) = state.sessions.get_mut(&token) {
                session.turns.goals.restart_load = restart;
            }
            if let Some(thread) = &reloaded {
                state.thread_resumed(thread);
            }
            state.replay_early(&native_id);
            token
        })
        .await
        .map_err(|e| open_failed(&e))?;
    drop(opening);
    Ok(Opened {
        session: Arc::new(CodexSession::new(
            shared,
            process,
            token,
            request.thread_id,
            thread.id,
        )),
        provider_thread: Box::new(provider_thread),
        provider_session: Box::new(provider_session),
        updates,
    })
}

fn record<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, serde_json::Error> {
    serde_json::from_value(value)
}

/// The record of a thread made by a fork.
pub(super) fn forked_thread(
    value: Value,
) -> Result<OrchestrationV2ProviderThread, serde_json::Error> {
    record(value)
}
