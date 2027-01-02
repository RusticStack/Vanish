//! Opening a session: a program with one conversation.

use std::fmt::Display;
use std::sync::Arc;

use serde_json::json;
use tokio::sync::mpsc;
use vanish_acp::{Agent, Error, SessionInfo, SessionOptions};
use vanish_contracts::{
    OrchestrationV2ProviderCapabilities, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderThreadStatus,
};

use super::Shared;
use super::process::Handle;
use super::records::read;
use super::session::AcpSession;
use super::settings::{Source, session_options};
use super::state::{Beginning, SIGN_IN, State};
use crate::ids;
use crate::model::{OpenSession, Opened, ProviderError, ProviderErrorKind, ProviderResult};
use crate::sessions::bridge::strong_ref;

/// Updates a session may hold before its reader is waited for.
const UPDATES: usize = 256;

pub(super) fn failed(
    kind: ProviderErrorKind,
    message: String,
    cause: &dyn Display,
) -> ProviderError {
    let mut error = ProviderError::new(kind, message);
    error.cause = Some(cause.to_string());
    error
}

/// Why there is no agent.
#[derive(Debug, thiserror::Error)]
pub(super) enum ConnectError {
    #[error("{0}")]
    SignIn(&'static str),
    #[error(
        "Antigravity CLI {found} is too old: version {minimum} or later is needed, because older \
         versions share one Google sign-in between all profiles. Run `agy update`, then retry."
    )]
    TooOld { found: String, minimum: String },
    #[error(
        "This conversation may still be open in another program, and this version of the \
         Antigravity CLI cannot continue in a copy of it. Close it there or run `agy update`, \
         then retry."
    )]
    NoFork,
    #[error(transparent)]
    Agent(Error),
}

fn version(version: [u32; 3]) -> String {
    let [major, minor, patch] = version;
    format!("{major}.{minor}.{patch}")
}

/// Starts the program and opens the conversation.
pub(super) async fn connect(
    shared: &Shared,
    options: &SessionOptions,
) -> Result<(Agent, SessionInfo), ConnectError> {
    let (agent, info) = shared
        .host
        .connect(options)
        .await
        .map_err(|error| match error {
            Error::AuthRequired(_) => {
                ConnectError::SignIn(shared.cli().map_or(SIGN_IN, vanish_acp::Cli::sign_in))
            }
            // The only thing that is refused before a request goes out.
            Error::Invalid(_) if options.fork.is_some() && shared.cli().is_none() => {
                ConnectError::NoFork
            }
            error => ConnectError::Agent(error),
        })?;
    let old = info
        .version()
        .zip(shared.agency.minimum_version)
        .filter(|(found, minimum)| found < minimum);
    if let Some((found, minimum)) = old {
        agent.stop().await;
        return Err(ConnectError::TooOld {
            found: version(found),
            minimum: version(minimum),
        });
    }
    Ok((agent, info))
}

/// What this program can do besides what every supported one can.
fn capabilities(shared: &Shared, info: &SessionInfo) -> OrchestrationV2ProviderCapabilities {
    let mut capabilities = shared.capabilities();
    if shared.cli().is_some() {
        capabilities.sessions.supports_model_switch_in_session = info.option("model").is_some();
        capabilities
            .sessions
            .supports_runtime_mode_switch_in_session = !info.mode_ids().is_empty();
    }
    let loads = info.agent["agentCapabilities"]["loadSession"] == true;
    capabilities.threads.can_fork_thread = info.can_fork();
    capabilities.threads.can_read_thread_snapshot = loads;
    capabilities
        .checkpointing
        .provider_can_read_conversation_snapshot = loads;
    capabilities
}

/// The record of a conversation nothing is known of yet.
pub(super) fn new_thread(
    shared: &Shared,
    session_id: &vanish_contracts::ProviderSessionId,
    thread_id: &vanish_contracts::ThreadId,
    native_id: &str,
) -> Option<OrchestrationV2ProviderThread> {
    let driver = &shared.agency.driver;
    let instance_id = &shared.config.instance_id;
    let now = shared.env.clock.now();
    read(json!({
        "id": ids::provider_thread(driver, Some(instance_id), native_id),
        "driver": driver,
        "providerInstanceId": instance_id,
        "providerSessionId": session_id,
        "appThreadId": thread_id,
        "ownerNodeId": null,
        "nativeThreadRef": strong_ref(driver, native_id),
        "nativeConversationHeadRef": null,
        "nativeMetadata": { "itemIdentityVersion": 2 },
        "status": "idle",
        "firstRunOrdinal": null,
        "lastRunOrdinal": null,
        "handoffIds": [],
        "forkedFrom": null,
        "createdAt": now,
        "updatedAt": now,
    }))
}

pub(super) async fn open(shared: Arc<Shared>, request: OpenSession) -> ProviderResult<Opened> {
    let session_id = request.provider_session_id.clone();
    let driver = shared.agency.driver.as_str();
    let open_failed = |cause: &dyn Display| {
        failed(
            ProviderErrorKind::OpenSession,
            format!(
                "Failed to open {driver} provider session {}.",
                session_id.as_str()
            ),
            cause,
        )
    };
    let recorded = request.provider_thread.as_deref().and_then(|thread| {
        let native = thread.native_thread_ref.as_ref()?.native_id.clone()?;
        Some(native)
    });
    let native_id = recorded.or_else(|| request.initial_native_thread_id.clone());
    let source = match native_id {
        None => Source::New,
        Some(native) if request.fork_native_session => Source::Fork(native),
        Some(native) => Source::Resume(native),
    };
    let resumes = matches!(source, Source::Resume(_));
    let mcp = shared.host.mcp_session(&request.thread_id).await;
    let options = session_options(&shared, &request.runtime_policy, mcp.as_ref(), source);
    let (agent, info) = connect(&shared, &options).await.map_err(|error| {
        match (&error, &request.provider_thread) {
            (ConnectError::SignIn(_), _) => {
                let mut failure = open_failed(&error);
                failure.kind = ProviderErrorKind::SignInRequired;
                failure
            }
            (ConnectError::NoFork, _) => {
                failed(ProviderErrorKind::ForkThread, error.to_string(), &error)
            }
            // The conversation itself was not opened; anything else is about the program.
            (ConnectError::Agent(Error::Rpc { .. }), Some(thread)) if resumes => failed(
                ProviderErrorKind::ResumeThread,
                format!(
                    "Failed to resume {driver} provider thread {}.",
                    thread.id.as_str()
                ),
                &error,
            ),
            _ => open_failed(&error),
        }
    })?;

    let now = shared.env.clock.now();
    let provider_thread = match request.provider_thread.map(|thread| *thread) {
        Some(mut thread) => {
            thread.provider_session_id = Some(session_id.clone());
            thread.provider_instance_id = shared.config.instance_id.clone();
            thread.status = OrchestrationV2ProviderThreadStatus::Idle;
            thread.native_thread_ref = Some(strong_ref(&shared.agency.driver, &info.session_id));
            thread.updated_at = now;
            Some(thread)
        }
        None => new_thread(&shared, &session_id, &request.thread_id, &info.session_id),
    };
    let provider_session: Option<OrchestrationV2ProviderSession> = read(json!({
        "id": session_id,
        "driver": shared.agency.driver,
        "providerInstanceId": shared.config.instance_id,
        "status": "ready",
        "cwd": options.cwd.to_string_lossy(),
        "model": request.model_selection.model,
        "capabilities": capabilities(&shared, &info),
        "createdAt": now,
        "updatedAt": now,
        "lastError": null,
    }));
    let Some((provider_thread, provider_session)) = provider_thread.zip(provider_session) else {
        agent.stop().await;
        return Err(open_failed(&"The session's records could not be built."));
    };

    let (tx, updates) = mpsc::channel(UPDATES);
    let resumable = info.can_resume();
    let state = State::new(Beginning {
        shared: Arc::clone(&shared),
        thread_id: request.thread_id.clone(),
        session_id: session_id.clone(),
        cwd: options.cwd.clone(),
        provider_thread: provider_thread.clone(),
        runtime: request.runtime_policy,
        agent,
        info,
        options,
        tx,
    });
    Ok(Opened {
        session: Arc::new(AcpSession::new(
            shared,
            Handle::start(state),
            request.thread_id,
            session_id,
            resumable,
        )),
        provider_thread: Box::new(provider_thread),
        provider_session: Box::new(provider_session),
        updates,
    })
}
