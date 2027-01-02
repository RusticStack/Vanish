//! What the core asks of an open session.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use vanish_acp::Error;
use vanish_contracts::{
    ModelSelection, OrchestrationV2Actor, OrchestrationV2CreationSource,
    OrchestrationV2ProviderRef, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    ProviderSessionId, ProviderThreadId, ProviderTurnId, ThreadId,
};

use super::Shared;
use super::input::{self, is_compaction, is_slash_command, skill_commands};
use super::open::{ConnectError, connect, failed, new_thread};
use super::process::{Closed, Handle};
use super::settings::{self, Setting, Source, session_options};
use super::state::{State, SteerRefusal, Stop};
use crate::model::{
    BoxFuture, ForkInput, ProviderError, ProviderErrorKind, ProviderResult, ProviderSession,
    RequestAnswer, RollbackTarget, RuntimePolicy, SessionWork, SteerInput, TurnInput, TurnMessage,
};
use crate::sessions::mcp::McpSession;
use crate::sessions::mentions::mentions;

/// How long the agent may take to end a turn after a Stop.
const STOP_CONFIRM: Duration = Duration::from_secs(10);
/// How long the agent may take for a setting or a copy.
const REQUEST: Duration = Duration::from_secs(90);
/// How long a new session may take to name its commands.
const COMMANDS: Duration = Duration::from_secs(2);
const INVALID_PARAMS: i64 = -32602;

/// Why something could not be done, as text for the user or the log.
#[derive(Debug, thiserror::Error)]
enum Fault {
    #[error(transparent)]
    Closed(#[from] Closed),
    #[error(transparent)]
    Connect(#[from] ConnectError),
    #[error("{0}")]
    Refused(String),
    /// The agent does not compact.
    #[error("The agent offers no /compact command.")]
    NoCompaction,
    #[error("{0}")]
    Text(String),
    #[error(transparent)]
    Agent(#[from] Error),
}

#[derive(Clone)]
pub(super) struct AcpSession {
    shared: Arc<Shared>,
    handle: Arc<Handle>,
    thread_id: ThreadId,
    session_id: ProviderSessionId,
    resumable: bool,
}

fn is_continuation(turn: &TurnInput) -> bool {
    let origin = &turn.message.origin;
    origin.created_by == OrchestrationV2Actor::Agent
        && origin.creation_source == OrchestrationV2CreationSource::Provider
}

fn lists(commands: &Value, name: &str) -> bool {
    commands
        .as_array()
        .into_iter()
        .flatten()
        .any(|command| command["name"] == name)
}

fn native_id(thread: &OrchestrationV2ProviderThread) -> Option<String> {
    let native: &OrchestrationV2ProviderRef = thread.native_thread_ref.as_ref()?;
    native.native_id.clone()
}

impl AcpSession {
    pub(super) fn new(
        shared: Arc<Shared>,
        handle: Arc<Handle>,
        thread_id: ThreadId,
        session_id: ProviderSessionId,
        resumable: bool,
    ) -> Self {
        Self {
            shared,
            handle,
            thread_id,
            session_id,
            resumable,
        }
    }

    async fn with<R: Send + 'static>(
        &self,
        job: impl FnOnce(&mut State) -> R + Send + 'static,
    ) -> Result<R, Closed> {
        self.handle.with(job).await
    }

    fn driver(&self) -> &str {
        self.shared.agency.driver.as_str()
    }

    /// For error texts; empty once the session is gone.
    async fn provider_thread_id(&self) -> String {
        self.with(|state| state.provider_thread.id.as_str().to_owned())
            .await
            .unwrap_or_default()
    }

    async fn call(&self, method: &'static str, params: Value) -> Result<Value, Fault> {
        let answer = self
            .with(move |state| state.call(method, params))
            .await?
            .map_err(Fault::Text)?;
        let result = tokio::time::timeout(REQUEST, answer)
            .await
            .map_err(|_| Error::Timeout(method))?
            .map_err(|_| Fault::Text("The agent's process has ended.".into()))?;
        if let Some(cli) = self.shared.cli()
            && result.as_ref().is_err_and(|e| e.needs_login())
        {
            self.shared.host.login_required();
            return Err(Fault::Connect(ConnectError::SignIn(cli.sign_in())));
        }
        Ok(result.map_err(Error::from)?)
    }

    /// Makes a change of the session and keeps what the agent answered.
    async fn apply(&self, setting: Setting) -> Result<(), Fault> {
        let result = self.call(setting.method, setting.params.clone()).await?;
        if self.shared.cli().is_some()
            && setting.method == "session/set_config_option"
            && !result["configOptions"].is_array()
        {
            return Err(Fault::Refused(
                "The agent did not confirm its settings. No prompt was sent.".to_owned(),
            ));
        }
        self.with(move |state| settings::applied(&mut state.info, &setting, &result))
            .await?;
        Ok(())
    }

    /// Starts another program in place of the old one.
    async fn reconnect(
        &self,
        policy: &RuntimePolicy,
        mcp: Option<&McpSession>,
        source: Source,
    ) -> Result<(), Fault> {
        if let Some(gone) = self.with(State::replace_agent).await? {
            // An error means the task ended, which the next call reports.
            let _ = gone.await;
        }
        let options = session_options(&self.shared, policy, mcp, source);
        let (agent, info) = connect(&self.shared, &options).await?;
        self.with(move |state| state.connected(agent, info, options))
            .await?;
        Ok(())
    }

    /// Gives the session the model, options and mode of the turn.
    async fn configure(
        &self,
        selection: &ModelSelection,
        policy: &RuntimePolicy,
    ) -> Result<(), Fault> {
        let (wanted, config) = (selection.clone(), Arc::clone(&self.shared));
        let model = self
            .with(move |state| {
                settings::model(&state.info, &wanted, config.config.default_model.as_deref())
            })
            .await?
            .map_err(|cause| {
                tracing::warn!(cause, "the model is not offered");
                Fault::Refused(settings::refused_model(&selection.model))
            })?;
        let mut changed = model.is_some();
        if let Some(model) = model {
            self.apply(model).await.map_err(|fault| match fault {
                Fault::Agent(error) if error.rpc_code() == Some(INVALID_PARAMS) => {
                    Fault::Refused(settings::refused_model(&selection.model))
                }
                fault => fault,
            })?;
        }
        let wanted = selection.clone();
        let options = self
            .with(move |state| settings::options(&state.info, &wanted))
            .await?;
        changed |= !options.is_empty();
        for option in options {
            match self.apply(option.clone()).await {
                // Offered values can differ between models.
                Err(Fault::Agent(error)) if error.rpc_code() == Some(INVALID_PARAMS) => {
                    if self.shared.cli().is_some() {
                        return Err(Fault::Refused(settings::refused_option(
                            option.params["configId"].as_str().unwrap_or_default(),
                        )));
                    }
                    tracing::warn!(%error, params = %option.params, "the agent refused an option");
                }
                result => result?,
            }
        }
        let (wanted, runtime) = (selection.clone(), policy.clone());
        let mode = self
            .with(move |state| {
                state.policy = settings::policy(&state.shared, &runtime);
                let interaction = runtime.interaction_mode;
                state.runtime = runtime;
                settings::mode(&state.info, &wanted, &state.policy, interaction)
            })
            .await?;
        if let Some(mode) = mode {
            self.apply(mode).await?;
            changed = true;
        }
        self.with(move |state| {
            // Some CLIs return the new choices only in set_config_option's reply.
            if changed && state.shared.cli().is_some() {
                state.shared.host.session_changed(&state.cwd, &state.info);
            }
            state.configured_mode = state.info.current_mode().1.map(str::to_owned);
            state.hold_back().map_err(Fault::Agent)
        })
        .await??;
        Ok(())
    }

    async fn start(&self, turn: TurnInput) -> Result<(), Fault> {
        let _switch = self.handle.switch.lock().await;
        if is_continuation(&turn) {
            return self
                .with(move |state| state.continue_turn(turn))
                .await?
                .map_err(Fault::Text);
        }
        let (active, running) = self
            .with(|state| (state.active_turn(), state.has_agent()))
            .await?;
        if let Some(active) = active {
            return Err(Fault::Text(format!(
                "ACP provider turn {} is still active",
                active.as_str()
            )));
        }
        let policy = &turn.runtime_policy;
        let mcp = self.shared.host.mcp_session(&self.thread_id).await;
        if !running {
            let source = native_id(&turn.provider_thread).map_or(Source::New, Source::Resume);
            self.reconnect(policy, mcp.as_ref(), source).await?;
        }
        if is_compaction(&turn.message.text, &turn.message.attachments)
            && !lists(&self.commands().await?, "compact")
        {
            return Err(Fault::NoCompaction);
        }
        let configured = self.configure(&turn.model_selection, policy).await;
        if configured.is_err() && !running {
            // A conversation that was reopened may lack its options; the next try reopens it.
            self.with(State::replace_agent).await?;
        }
        configured?;
        let info = self.with(|state| state.info.clone()).await?;
        let text = self.chosen_skills(&turn.message, turn.user_text()).await?;
        let message = input::message(
            text,
            &turn.message.attachments,
            &self.shared.host.attachments_dir(),
            &info,
        )
        .await
        .map_err(Fault::Text)?
        .with_instructions(self.shared.agency.name, &info, &turn, mcp.as_ref());
        self.with(move |state| state.begin(turn, message))
            .await?
            .map_err(Fault::Text)
    }

    /// The commands the agent lists. A new session does so a moment after it opened.
    async fn commands(&self) -> Result<Value, Closed> {
        if let Some(known) = self.with(State::commands_known).await? {
            // Without an answer in time there are none.
            let _ = tokio::time::timeout(COMMANDS, known).await;
        }
        self.with(|state| state.info.commands.clone()).await
    }

    /// The skills the user chose in the message, as commands of the agent, and the rest of its
    /// text. `user_text` is the end of the text that the user wrote.
    async fn chosen_skills<'a>(
        &self,
        message: &'a TurnMessage,
        user_text: &str,
    ) -> Result<(String, Cow<'a, str>), Closed> {
        let text = message.text.as_str();
        let unchanged = (String::new(), Cow::Borrowed(text));
        // Another agent's `$name` is as likely a variable.
        if message.origin.created_by != OrchestrationV2Actor::User
            || is_slash_command(user_text)
            || mentions(user_text).next().is_none()
        {
            return Ok(unchanged);
        }
        if let Some(cli) = self.shared.cli() {
            if cli == vanish_acp::Cli::Grok && !user_text.trim_start().starts_with('$') {
                return Ok(unchanged);
            }
            let commands = self.commands().await?;
            let skills = commands
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|command| cli.skill_name(command))
                .collect();
            let from = text.len() - user_text.len();
            return Ok(match cli {
                vanish_acp::Cli::Grok => input::grok_skill(text, from, &skills),
                vanish_acp::Cli::Devin => (String::new(), input::devin_skills(text, from, &skills)),
            });
        }
        let cwd = self.with(|state| state.cwd.clone()).await?;
        let skills = self.shared.host.skills(&cwd).await;
        if !mentions(user_text).any(|(_, name)| skills.contains(name)) {
            return Ok(unchanged);
        }
        let commands = self.commands().await?;
        let from = text.len() - user_text.len();
        let (prefix, rest) = skill_commands(text, from, |name| {
            skills.contains(name) && lists(&commands, name)
        });
        Ok((prefix, Cow::Borrowed(rest)))
    }

    async fn run_turn(&self, turn: TurnInput) -> ProviderResult<()> {
        let message = format!(
            "Failed to start run {} on {} provider thread {}.",
            turn.run_id.as_str(),
            self.driver(),
            turn.provider_thread.id.as_str()
        );
        self.start(turn).await.map_err(|fault| {
            let kind = match &fault {
                Fault::NoCompaction => ProviderErrorKind::CompactionUnsupported,
                Fault::Connect(ConnectError::SignIn(_)) => ProviderErrorKind::SignInRequired,
                _ => ProviderErrorKind::TurnStart,
            };
            let mut error = failed(kind, message, &fault);
            error.refused_before_prompt = matches!(fault, Fault::NoCompaction | Fault::Refused(_));
            error
        })
    }

    async fn send_steer(&self, input: SteerInput) -> Result<(), SteerRefusal> {
        let fault = |fault: Closed| SteerRefusal::Failed(fault.to_string());
        let info = self.with(|state| state.info.clone()).await.map_err(fault)?;
        let text = self.chosen_skills(&input.message, &input.message.text);
        let message = input::message(
            text.await.map_err(fault)?,
            &input.message.attachments,
            &self.shared.host.attachments_dir(),
            &info,
        )
        .await
        .map_err(SteerRefusal::Failed)?;
        let _switch = self.handle.switch.lock().await;
        self.with(move |state| state.steer(&input, message))
            .await
            .map_err(fault)?
    }

    async fn rewind(&self) -> Result<OrchestrationV2ProviderThread, Fault> {
        let _switch = self.handle.switch.lock().await;
        let (active, policy) = self
            .with(|state| (state.active_turn(), state.runtime.clone()))
            .await?;
        if let Some(active) = active {
            return Err(Fault::Text(format!(
                "Cannot roll back ACP provider thread while turn {} is active",
                active.as_str()
            )));
        }
        let mcp = self.shared.host.mcp_session(&self.thread_id).await;
        self.reconnect(&policy, mcp.as_ref(), Source::New).await?;
        Ok(self.with(State::rewound).await?)
    }

    async fn copy(&self, input: &ForkInput) -> Result<OrchestrationV2ProviderThread, Fault> {
        let _switch = self.handle.switch.lock().await;
        let source = &input.source_provider_thread;
        let native = native_id(source)
            .ok_or_else(|| Fault::Text("The conversation has no native session yet.".into()))?;
        let head = input.source_turns.iter().max_by_key(|turn| turn.ordinal);
        if input.provider_turn_id.is_some()
            && input.provider_turn_id.as_ref() != head.map(|turn| &turn.id)
        {
            return Err(Fault::Text(
                "ACP session/fork can only fork the current session head".into(),
            ));
        }
        let (running, policy) = self
            .with(|state| (state.has_agent(), state.runtime.clone()))
            .await?;
        if !running {
            let mcp = self.shared.host.mcp_session(&self.thread_id).await;
            self.reconnect(&policy, mcp.as_ref(), Source::Resume(native.clone()))
                .await?;
        }
        let (forks, closes) = self
            .with(|state| {
                let session = &state.info.agent["agentCapabilities"]["sessionCapabilities"];
                (state.info.can_fork(), !session["close"].is_null())
            })
            .await?;
        if !forks {
            return Err(Fault::Text(
                "ACP driver did not negotiate session/fork".into(),
            ));
        }
        // The copy gets its tools when its own thread opens it.
        let params = json!({"sessionId": native, "cwd": policy.cwd, "mcpServers": []});
        let forked = self.call("session/fork", params).await?;
        let forked = forked["sessionId"]
            .as_str()
            .ok_or_else(|| Fault::Text("The agent did not name the copy.".into()))?
            .to_owned();
        if closes {
            // Another program will open it, so this one lets go of it.
            let params = json!({"sessionId": forked});
            if let Err(error) = self.call("session/close", params).await {
                tracing::debug!(%error, "could not close the copy of a session");
            }
        }
        let mut thread = new_thread(
            &self.shared,
            &self.session_id,
            &input.target_thread_id,
            &forked,
        )
        .ok_or_else(|| Fault::Text("The copy's record could not be built.".into()))?;
        thread.forked_from = Some(vanish_contracts::OrchestrationV2ProviderThreadForkedFrom {
            provider_thread_id: source.id.clone(),
            provider_turn_id: input.provider_turn_id.clone(),
            checkpoint_id: None,
        });
        Ok(thread)
    }
}

impl ProviderSession for AcpSession {
    fn start_turn(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(self.run_turn(turn))
    }

    /// `agy` compacts when it reads its own command.
    fn compact(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(self.run_turn(turn))
    }

    fn steer(&self, input: SteerInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let turn_id = input.provider_turn_id.as_str().to_owned();
            match self.send_steer(input).await {
                Ok(()) => Ok(()),
                Err(SteerRefusal::Declined) => Err(ProviderError::new(
                    ProviderErrorKind::SteerDeclined,
                    "The turn takes no message now, so this one becomes the next turn.",
                )),
                Err(SteerRefusal::Failed(cause)) => Err(failed(
                    ProviderErrorKind::SteerRun,
                    format!(
                        "Failed to steer active run {turn_id} on {} provider thread {}.",
                        self.driver(),
                        self.provider_thread_id().await
                    ),
                    &cause,
                )),
            }
        })
    }

    fn interrupt(
        &self,
        provider_turn_id: ProviderTurnId,
        request_runtime_restart: bool,
    ) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let id = provider_turn_id.as_str().to_owned();
            let driver = self.driver();
            let stop = self
                .with(move |state| state.interrupt(&provider_turn_id, request_runtime_restart))
                .await
                .map_err(|closed| {
                    failed(
                        ProviderErrorKind::Interrupt,
                        format!("Failed to interrupt {driver} provider turn {id}."),
                        &closed,
                    )
                })?;
            match stop {
                Stop::Done => Ok(()),
                Stop::Ended => Err(ProviderError::new(
                    ProviderErrorKind::NothingToInterrupt,
                    format!("The {driver} provider turn {id} has already ended."),
                )),
                // An error means the session closed, and the turn with it.
                Stop::Waiting(ended) => tokio::time::timeout(STOP_CONFIRM, ended)
                    .await
                    .map(|_| ())
                    .map_err(|_| {
                        ProviderError::new(
                            ProviderErrorKind::InterruptTimeout,
                            format!(
                                "The {driver} provider did not confirm stopping turn {id} within \
                                 {} ms.",
                                STOP_CONFIRM.as_millis()
                            ),
                        )
                    }),
            }
        })
    }

    fn respond(&self, answer: RequestAnswer) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let id = answer.request_id.as_str().to_owned();
            let fail = |cause: &dyn std::fmt::Display| {
                failed(
                    ProviderErrorKind::RuntimeRequestResponse,
                    format!(
                        "Failed to respond to {} runtime request {id}.",
                        self.driver()
                    ),
                    cause,
                )
            };
            self.with(move |state| state.answer(&answer))
                .await
                .map_err(|closed| fail(&closed))?
                .map_err(|cause| fail(&cause))
        })
    }

    fn fork(
        &self,
        input: ForkInput,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        Box::pin(async move {
            self.copy(&input).await.map_err(|fault| {
                failed(
                    ProviderErrorKind::ForkThread,
                    format!(
                        "Failed to fork {} provider thread {}.",
                        self.driver(),
                        input.source_provider_thread.id.as_str()
                    ),
                    &fault,
                )
            })
        })
    }

    /// ACP cannot rewind a conversation, so a new one begins and the core hands the kept history
    /// over.
    fn rollback(
        &self,
        _: RollbackTarget,
        _: Vec<OrchestrationV2ProviderTurn>,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        Box::pin(async move {
            let id = self.provider_thread_id().await;
            if self.shared.cli().is_some() {
                return Err(ProviderError::new(
                    ProviderErrorKind::RollbackThread,
                    "This agent does not offer conversation rollback.",
                ));
            }
            self.rewind().await.map_err(|fault| {
                failed(
                    ProviderErrorKind::RollbackThread,
                    format!(
                        "Failed to roll back {} provider thread {id}.",
                        self.driver()
                    ),
                    &fault,
                )
            })
        })
    }

    fn close(&self) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            // A session that is closed already is what was asked for.
            let _ = self.with(State::close).await;
            self.handle.closed().await;
            Ok(())
        })
    }

    fn release_continuation(&self, _: ProviderThreadId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // Nothing is kept by a closed session.
            let _ = self.with(State::drop_late).await;
        })
    }

    fn await_background_tasks(
        &self,
        task_ids: Vec<String>,
        awaited: bool,
        _: bool,
    ) -> BoxFuture<'_, ProviderResult<Vec<String>>> {
        Box::pin(async move {
            // The agent waits for all of them or none: it does not tell them apart.
            let matched = self
                .with(move |state| state.await_background(awaited))
                .await
                .unwrap_or(false);
            Ok(if matched { task_ids } else { Vec::new() })
        })
    }

    fn work(&self) -> BoxFuture<'_, Option<SessionWork>> {
        Box::pin(async move {
            self.with(|state| SessionWork {
                background: Some(state.has_background_work()),
                detached: Some(state.has_detached_command()),
            })
            .await
            .ok()
        })
    }

    fn processes(&self) -> BoxFuture<'_, Option<Vec<u32>>> {
        Box::pin(async move { self.with(|state| state.processes()).await.ok().flatten() })
    }

    fn background_tasks_end_with_process(&self) -> bool {
        true
    }

    fn can_resume_after_restart(&self) -> bool {
        self.resumable
    }

    fn completed_idle_timeout(&self) -> Option<Duration> {
        (self.shared.agency.driver.as_str() == super::DRIVER).then_some(Duration::from_secs(30))
    }
}
