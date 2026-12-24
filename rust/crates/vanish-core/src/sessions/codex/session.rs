//! One open Codex thread as a [`ProviderSession`]: starting, steering and stopping turns,
//! `/goal`, rollback and fork. Requests to Codex are made here; the state is read and changed
//! through [`Process::with`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;
use url::{Position, Url};
use vanish_codex::{Codex, Input};
use vanish_contracts::{
    ModelSelection, OrchestrationV2ProviderGoalStatus as GoalStatus, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderThreadStatus, OrchestrationV2ProviderTurn,
    OrchestrationV2ProviderTurnStatus as TurnStatus, OrchestrationV2TurnItemStatus as Status,
    ProviderTurnId, RunAttemptId, RunId, ThreadId,
};

use super::Shared;
use super::config::ServerNames;
use super::goals::{Activation, RestartLoad, describe, goal_from_codex};
use super::input::codex_input;
use super::open::{LoadedConfig, forked_thread, seconds};
use super::process::Process;
use super::records::{self, Load, reasoning_effort, service_tier, takes_audio, thread_options};
use super::requests::Answer;
use super::retry::Retry;
use super::state::{Job, McpSignIn, State};
use super::turns::{Finish, PendingRoot, Phase, Terminal, Turn};
use crate::decide::policy::{GoalCommand, parse_goal_command};
use crate::ids;
use crate::model::{
    BoxFuture, ForkInput, ProviderError, ProviderErrorKind, ProviderResult, ProviderSession,
    RequestAnswer, RollbackTarget, SteerInput, SteerStatus, TerminalStatus, TurnInput, TurnMessage,
    Update,
};
use crate::sessions::bridge::{TurnScope, strong_ref, terminal};
use crate::sessions::sign_in;

/// How long a turn start waits for the end of a turn no run owns.
const PREVIOUS_TURN_DEADLINE: Duration = Duration::from_secs(120);
/// How long Stop waits for Codex to confirm.
const STOP_CONFIRM: Duration = Duration::from_secs(10);
/// How long Stop spends pausing the goal before it interrupts the turn anyway.
const STOP_PAUSE: Duration = Duration::from_secs(1);
/// How long Codex may take to finish a sign-in to an MCP server.
const SIGN_IN_END: Duration = Duration::from_secs(30);
/// The same when its own page could not be opened.
const SIGN_IN_LATE: Duration = Duration::from_secs(2);
/// The longest goal objective Codex takes.
const MAX_GOAL_CHARS: usize = 4000;

const RETRY_STOPPED: &str = "Codex retry stopped before turn/start.";
const RETRY_EXPIRED: &str = "Codex retry deadline elapsed before turn/start.";

/// Background commands, each as its native thread and process id.
type Commands = Vec<(String, String)>;

/// Why a call failed, in words.
type Cause = String;

fn text_of(error: impl std::fmt::Display) -> Cause {
    error.to_string()
}

fn failed(kind: ProviderErrorKind, message: String, cause: Cause) -> ProviderError {
    let mut error = ProviderError::new(kind, message);
    error.cause = Some(cause);
    error
}

#[derive(Clone)]
pub(super) struct CodexSession {
    shared: Arc<Shared>,
    process: Arc<Process>,
    token: u64,
    thread_id: ThreadId,
    native_id: String,
}

/// Clears the pending turn when its start is dropped before `turn/start` was sent.
struct Unsent {
    session: CodexSession,
    input: Option<Arc<TurnInput>>,
}

impl Drop for Unsent {
    fn drop(&mut self) {
        if let Some(input) = self.input.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let session = self.session.clone();
            runtime.spawn(async move { session.clear_pending(input).await });
        }
    }
}

/// The next thing a turn start has to do.
enum Step {
    /// A turn no run owns is still open.
    Orphan(oneshot::Receiver<()>),
    /// The goal to mention in the prompt changed.
    Goal(Option<String>),
    /// Marked as sent: send it now. The attempts of the turns that exist already.
    Send(HashMap<String, RunAttemptId>),
}

/// The `/goal` command of a message. Codex cannot edit a goal: setting "edit <text>" would
/// replace the current one, so it shows it.
fn goal_command(message: &TurnMessage) -> Option<(GoalCommand, String)> {
    let command = parse_goal_command(&message.text, &message.attachments)?;
    let argument = message
        .text
        .trim()
        .strip_prefix("/goal")
        .unwrap_or_default()
        .trim();
    let edit = argument
        .to_lowercase()
        .strip_prefix("edit")
        .is_some_and(|rest| rest.starts_with(char::is_whitespace));
    let command = if edit { GoalCommand::Show } else { command };
    Some((command, argument.to_owned()))
}

/// Whether Codex has no goals at all.
fn goals_unsupported(error: &vanish_codex::Error) -> bool {
    match error {
        vanish_codex::Error::Request { code, message, .. } => {
            *code == vanish_codex::METHOD_NOT_FOUND
                || (*code == -32600
                    && (message == "goals feature is disabled"
                        || message.starts_with("Invalid request: unknown variant")))
        }
        _ => false,
    }
}

impl CodexSession {
    pub(super) fn new(
        shared: Arc<Shared>,
        process: Arc<Process>,
        token: u64,
        thread_id: ThreadId,
        native_id: String,
    ) -> Self {
        Self {
            shared,
            process,
            token,
            thread_id,
            native_id,
        }
    }

    async fn with<R: Send + 'static>(
        &self,
        job: impl FnOnce(&mut State) -> R + Send + 'static,
    ) -> Result<R, Cause> {
        self.process.with(job).await.map_err(text_of)
    }

    fn codex(&self) -> Result<Codex, Cause> {
        self.process.codex().map_err(text_of)
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, Cause> {
        self.codex()?.request(method, params).await.map_err(text_of)
    }

    /// The provider thread as the session knows it.
    async fn provider_thread(&self) -> Result<OrchestrationV2ProviderThread, Cause> {
        let token = self.token;
        self.with(move |state| {
            state
                .sessions
                .get(&token)
                .map(|session| session.provider_thread.clone())
        })
        .await?
        .ok_or_else(|| "The Codex session is closed.".to_owned())
    }

    async fn set_provider_thread(
        &self,
        thread: OrchestrationV2ProviderThread,
    ) -> Result<(), Cause> {
        let token = self.token;
        self.with(move |state| {
            if let Some(session) = state.sessions.get_mut(&token) {
                session.provider_thread = thread;
            }
        })
        .await
    }

    async fn clear_pending(&self, input: Arc<TurnInput>) {
        let token = self.token;
        // A closed process has no pending turn.
        let _ = self
            .with(move |state| state.clear_pending(token, &input))
            .await;
    }

    async fn input_items(
        &self,
        message: &TurnMessage,
        text: String,
        model: &str,
    ) -> Result<Vec<Input>, Cause> {
        let dir = self.shared.host.attachments_dir();
        let audio = takes_audio(&self.shared.host.models(), model);
        let attachments = message.attachments.clone();
        tokio::task::spawn_blocking(move || codex_input(&text, &attachments, &dir, audio))
            .await
            .map_err(text_of)?
            .map_err(text_of)
    }

    async fn begin_mcp_sign_in(&self, server: String) -> ProviderResult<Option<String>> {
        // A notice outlives its reason when the server was signed in elsewhere.
        let status = self
            .request(
                "mcpServerStatus/list",
                json!({
                    "serverName": server,
                    "threadId": self.native_id,
                    "detail": "toolsAndAuthOnly",
                }),
            )
            .await
            .unwrap_or_default();
        let entries = status["data"].as_array().into_iter().flatten();
        if entries
            .filter(|entry| entry["name"].as_str().is_none_or(|name| name == server))
            .any(|entry| entry["runtimeStatus"] == "connected")
        {
            return Ok(None);
        }
        // With the thread, Codex connects the server there once the sign-in succeeded.
        let started = self
            .request(
                "mcpServer/oauth/login",
                json!({ "name": server, "threadId": self.native_id }),
            )
            .await
            .map_err(|cause| {
                failed(
                    ProviderErrorKind::Protocol,
                    "codex provider protocol error: Failed to start a Codex MCP sign-in."
                        .to_owned(),
                    cause,
                )
            })?;
        let page = started["authorizationUrl"].as_str().unwrap_or_default();
        let url = Url::parse(page).map_err(|_| {
            sign_in::refused(format!(
                "Codex returned a sign-in page for {server} that Vanish can't open."
            ))
        })?;
        let named = |wanted: &str| {
            url.query_pairs()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.into_owned())
        };
        let redirect = named("redirect_uri").and_then(|redirect| Url::parse(&redirect).ok());
        if let (Some(redirect), Some(state)) = (redirect, named("state")) {
            let sign_in = McpSignIn {
                redirect,
                state,
                end: watch::Sender::new(None),
            };
            self.with(move |state| state.mcp_sign_ins.insert(server, sign_in))
                .await
                .map_err(|cause| {
                    failed(
                        ProviderErrorKind::SessionStopped,
                        "The Codex session has ended.".to_owned(),
                        cause,
                    )
                })?;
        }
        Ok(Some(page.to_owned()))
    }

    async fn finish_mcp_sign_in(&self, server: String, callback: String) -> ProviderResult<()> {
        let name = server.clone();
        let sign_in = self
            .with(move |state| state.mcp_sign_ins.get(&name).cloned())
            .await
            .ok()
            .flatten()
            .ok_or_else(|| sign_in::refused(format!("Start the sign-in to {server} again.")))?;
        let mut end = sign_in.end.subscribe();
        // A browser on this computer may have opened Codex's own page already.
        let ended = end.borrow().is_some();
        let delivered = if ended {
            true
        } else {
            let callback = sign_in::callback_url(&callback, &sign_in.redirect, &sign_in.state)
                .ok_or_else(|| {
                    sign_in::refused(
                        "That address isn't from this sign-in. Paste the address your browser \
                         went to after you approved.",
                    )
                })?;
            if callback.scheme() != "http" || !sign_in::is_loopback(&callback) {
                let host = &callback[Position::BeforeHost..Position::AfterPort];
                return Err(sign_in::refused(format!(
                    "Codex takes this sign-in at {host}. Finish it in a browser that can reach \
                     that address."
                )));
            }
            // Codex stops listening once a browser was there, so a refused request can still
            // mean a finished sign-in.
            sign_in::deliver(&callback).await
        };
        let patience = if delivered { SIGN_IN_END } else { SIGN_IN_LATE };
        let ended = tokio::time::timeout(patience, end.wait_for(Option::is_some)).await;
        let ended = ended.map(|ended| ended.map(|ended| *ended));
        let succeeded = match ended {
            Ok(Ok(ended)) => ended == Some(true),
            _ => {
                let what = if delivered { "finish" } else { "take" };
                return Err(sign_in::refused(format!(
                    "Codex didn't {what} the sign-in to {server}. Start again."
                )));
            }
        };
        let name = server.clone();
        // A closed process has forgotten it.
        let _ = self
            .with(move |state| {
                // A newer start may have taken its place.
                let own = state.mcp_sign_ins.get(&name);
                if own.is_some_and(|own| own.end.same_channel(&sign_in.end)) {
                    state.mcp_sign_ins.remove(&name);
                }
            })
            .await;
        if succeeded {
            Ok(())
        } else {
            Err(sign_in::refused(format!(
                "{server} didn't accept the sign-in. Start again."
            )))
        }
    }

    async fn apply_thread_name(&self, name: String) {
        let token = self.token;
        let native_id = self.native_id.clone();
        let wanted = name.clone();
        let send = self
            .with(move |state| {
                state.deferred_names.remove(&token);
                if state.shared.thread_names().get(&native_id) == Some(&wanted) {
                    return false;
                }
                if state.is_resuming() {
                    // Forgotten until it is sent, so that the next turn would send it again.
                    state.shared.thread_names().remove(&native_id);
                    state.deferred_names.insert(token, wanted);
                    return false;
                }
                true
            })
            .await;
        if send != Ok(true) {
            return;
        }
        let Ok(codex) = self.codex() else { return };
        let renamed = codex.set_thread_name(&self.native_id, &name).await;
        named(&self.shared, &self.native_id, name, &renamed);
    }

    // Starting turns

    /// Loads what the turn needs and marks it pending.
    async fn prepare(&self, input: Arc<TurnInput>, has_prompt: bool) -> Result<Prepared, Cause> {
        let token = self.token;
        let host = &self.shared.host;
        let mcp = host.mcp_session(&self.thread_id).await;
        let models = host.models();
        let codex = self.codex()?;
        let config = codex
            .read_config(input.runtime_policy.cwd.as_deref())
            .await
            .inspect_err(|error| tracing::debug!(%error, "Codex config read failed"))
            .ok();
        let summary = config
            .as_ref()
            .and_then(|config| config.reasoning_summary.clone());
        let names = config.map(|config| ServerNames::read(&config.raw));
        let background = self
            .shared
            .env
            .settings
            .settings()
            .background_compaction_enabled;
        let loaded = self
            .with(move |state| {
                state
                    .sessions
                    .get(&token)
                    .map(|session| session.loaded.clone())
            })
            .await?
            .ok_or_else(|| "The Codex session is closed.".to_owned())?;
        // Reloading without the server list would lose the user's disabled MCP overrides. Only
        // a fresh load drops a removed server's override or changes background compaction.
        if let Some(names) = &names
            && (loaded.background_compaction != background
                || loaded
                    .servers
                    .iter()
                    .any(|name| !names.all().contains(name)))
        {
            codex
                .unsubscribe_thread(&self.native_id)
                .await
                .map_err(text_of)?;
            let mut options = thread_options(Load {
                thread_id: Some(self.thread_id.as_str()),
                mcp: mcp.as_ref(),
                names,
                policy: None,
                selection: None,
                models: &models,
                background_compaction: background,
            });
            options.reasoning_effort = reasoning_effort(&models, &input.model_selection);
            let resuming = self.process.resuming();
            let resumed = codex
                .resume_thread(&self.native_id, &options)
                .await
                .map_err(text_of)?;
            drop(resuming);
            let loaded = LoadedConfig {
                servers: names.all().iter().cloned().collect(),
                background_compaction: background,
                has_vanish_mcp: mcp.is_some(),
            };
            self.with(move |state| {
                state.thread_resumed(&resumed);
                if let Some(session) = state.sessions.get_mut(&token) {
                    session.loaded = loaded;
                }
            })
            .await?;
        }
        self.with(move |state| {
            if let Some(session) = state.sessions.get_mut(&token) {
                session.turns.pending = Some(PendingRoot {
                    input,
                    has_prompt,
                    start_sent: false,
                });
            }
        })
        .await?;
        Ok(Prepared {
            mcp,
            models,
            summary,
        })
    }

    /// `turn/start` for the run's turn (`startNativeTurn`). `restart_goal` says the turn goes
    /// on with a goal a restart cut off; `budget` is what is left of a retry.
    pub(super) async fn start_native(
        &self,
        input: Arc<TurnInput>,
        prompt: Vec<Input>,
        restart_goal: bool,
        budget: Option<Duration>,
    ) -> Result<(), Cause> {
        let token = self.token;
        let mut unsent = Unsent {
            session: self.clone(),
            input: Some(Arc::clone(&input)),
        };
        let prepare = self.prepare(Arc::clone(&input), !prompt.is_empty());
        let prepared = match budget {
            Some(budget) => tokio::time::timeout(budget, prepare)
                .await
                .map_err(|_| RETRY_EXPIRED.to_owned())??,
            None => prepare.await?,
        };
        let retrying = budget.is_some();
        let mut items = prompt.clone();
        let mut objective: Option<String> = None;
        // A turn of no run can start, and the goal can change, at any point before the request.
        // So each step reads both again, and the last one marks the request sent with them.
        let previous = loop {
            let step = {
                let input = Arc::clone(&input);
                let objective = objective.clone();
                let has_prompt = !items.is_empty();
                self.with(move |state| {
                    state.start_step(token, &input, retrying, restart_goal, objective, has_prompt)
                })
                .await??
            };
            match step {
                Step::Orphan(ended) => {
                    // A turn that never ends fails this start: its prompt would join that turn.
                    tokio::time::timeout(PREVIOUS_TURN_DEADLINE, ended)
                        .await
                        .map_err(|_| {
                            "Codex did not report the end of the previous turn within 2 minutes; \
                             the new turn was not started."
                                .to_owned()
                        })?
                        // A dropped sender means the turn is no longer tracked.
                        .unwrap_or_default();
                }
                Step::Goal(wanted) => {
                    items = match &wanted {
                        Some(goal) => {
                            let context = format!(
                                "This thread's goal was not paused or changed, and it is still \
                                 active. Do not call create_goal. For context, the goal is: {goal}"
                            );
                            let message = &input.message;
                            let text = if message.text.is_empty() {
                                context
                            } else {
                                format!("{}\n\n{context}", message.text)
                            };
                            self.input_items(message, text, &input.model_selection.model)
                                .await?
                        }
                        None => prompt.clone(),
                    };
                    objective = wanted;
                }
                Step::Send(previous) => break previous,
            }
        };
        let mut request = records::turn(
            &self.native_id,
            &input,
            items,
            &prepared.models,
            prepared.mcp.as_ref(),
            prepared.summary,
            self.shared.config.subscription_sharing,
        );
        if self.shared.host.only_reads() {
            request.options.permissions.keep_read_only();
        }
        let context = request.context;
        self.with(move |state| {
            if let Some(session) = state.sessions.get_mut(&token) {
                session.context = context;
            }
        })
        .await?;
        // Sent now: a dropped call still has to register the turn Codex starts.
        unsent.input = None;
        let started = match self.codex() {
            Ok(codex) => codex
                .start_turn_reported(request.options)
                .await
                .map_err(text_of),
            Err(error) => Err(error),
        };
        let answered = match started {
            Ok(turn) => {
                let input = Arc::clone(&input);
                self.with(move |state| state.start_answered(token, &turn, &input, &previous))
                    .await?
            }
            Err(error) => Err(error),
        };
        if answered.is_err() {
            self.clear_pending(input).await;
        }
        answered
    }

    async fn start(&self, turn: TurnInput) -> Result<(), Cause> {
        let token = self.token;
        let continuation = turn.restart_continuation_of_run_id.is_some() || turn.resume;
        if !continuation && let Some((command, argument)) = goal_command(&turn.message) {
            return self.run_goal_command(turn, command, argument).await;
        }
        let restart_goal = self.continues_restart_load(&turn).await?;
        self.set_provider_thread((*turn.provider_thread).clone())
            .await?;
        let projected = turn.provider_thread.goal.clone();
        let waits = projected
            .is_some_and(|goal| goal.status == GoalStatus::Paused && goal.resume_on_wake.is_some());
        if !continuation && waits && !self.goal_known().await? {
            let answer = self
                .request("thread/goal/get", json!({ "threadId": self.native_id }))
                .await?;
            let goal = goal_from_codex(&answer["goal"]);
            self.with(move |state| state.record_goal(token, goal))
                .await?;
        }
        let wake = !continuation
            && self
                .with(move |state| {
                    state.sessions.get(&token).is_some_and(|session| {
                        let goals = &session.turns.goals;
                        goals.paused_for_wake
                            && matches!(&goals.goal, Some(Some(goal)) if goal.status == GoalStatus::Paused)
                    })
                })
                .await?;
        let model = turn.model_selection.model.clone();
        let text = turn.message.text.clone();
        let input = Arc::new(turn);
        if wake {
            let items = self.input_items(&input.message, text, &model).await?;
            self.activate_goal(input, items).await?;
        } else {
            // Not in start_native: a retry would replay its captured, possibly stale title.
            self.apply_thread_name(input.app_thread.title.clone()).await;
            let items = if input.resume {
                Vec::new()
            } else {
                self.input_items(&input.message, text, &model).await?
            };
            self.start_native(input, items, restart_goal, None).await?;
        }
        // Kept until the turn starts: Codex can report the turn it started on load until then.
        self.with(move |state| {
            if let Some(session) = state.sessions.get_mut(&token) {
                session.turns.goals.restart_load = None;
            }
        })
        .await
    }

    // Goals

    async fn goal_known(&self) -> Result<bool, Cause> {
        let token = self.token;
        self.with(move |state| {
            state
                .sessions
                .get(&token)
                .is_some_and(|session| session.turns.goals.goal.is_some())
        })
        .await
    }

    /// Reads the goal when Codex has not reported it yet: an unknown goal is not an absent one.
    async fn read_unreported_goal(&self) -> Result<(), Cause> {
        if self.goal_known().await? {
            return Ok(());
        }
        let token = self.token;
        let answer = self
            .codex()?
            .request("thread/goal/get", json!({ "threadId": self.native_id }))
            .await;
        let goal = match answer {
            Ok(answer) => goal_from_codex(&answer["goal"]),
            Err(error) if goals_unsupported(&error) => None,
            // A report that arrived during the failed read is the answer.
            Err(error) => {
                return if self.goal_known().await? {
                    Ok(())
                } else {
                    Err(text_of(error))
                };
            }
        };
        self.with(move |state| {
            let known = state
                .sessions
                .get(&token)
                .is_none_or(|session| session.turns.goals.goal.is_some());
            if !known {
                state.record_goal(token, goal);
                state.emit_goal_update(token, false);
            }
        })
        .await
    }

    /// Ends a restart load whose run did not take the goal over: the goal pauses, as it does for
    /// a turn no run owns. `run_ended` says the run no longer reads the session's updates.
    async fn end_load(&self, run_id: RunId, run_ended: bool) -> Result<(), Cause> {
        let token = self.token;
        let run = run_id.clone();
        let owned = self
            .with(move |state| {
                let Some(session) = state.sessions.get_mut(&token) else {
                    return false;
                };
                let goals = &mut session.turns.goals;
                let owned = goals
                    .restart_load
                    .as_ref()
                    .is_some_and(|load| load.run_id == run);
                if owned {
                    goals.updates_held = true;
                }
                owned
            })
            .await?;
        if !owned {
            return Ok(());
        }
        let paused = self.pause_restart_goal(&run_id).await;
        self.with(move |state| {
            let Some(session) = state.sessions.get_mut(&token) else {
                return;
            };
            let goals = &mut session.turns.goals;
            if let Some(load) = &mut goals.restart_load
                && load.run_id == run_id
            {
                match &paused {
                    Ok(()) => goals.restart_load = None,
                    // The goal can still be active. The load of a run that ended stays as
                    // ended, so no retry takes it, and the next end or turn pauses again.
                    Err(error) => {
                        tracing::warn!(%error, "pausing the Codex goal failed");
                        if run_ended {
                            load.ended = true;
                        }
                        if !load.ended {
                            goals.restart_load = None;
                        }
                    }
                }
            }
            goals.updates_held = false;
            state.emit_goal_update(token, run_ended);
        })
        .await
    }

    async fn pause_restart_goal(&self, run_id: &RunId) -> Result<(), Cause> {
        self.read_unreported_goal().await?;
        let token = self.token;
        let run = run_id.clone();
        // The read took time: a retry of the run can own the load by now.
        let active = self
            .with(move |state| {
                state.sessions.get(&token).is_some_and(|session| {
                    let goals = &session.turns.goals;
                    goals.is_active()
                        && goals
                            .restart_load
                            .as_ref()
                            .is_some_and(|load| load.run_id == run)
                })
            })
            .await?;
        if active {
            self.set_goal(json!({ "status": "paused" })).await?;
        }
        Ok(())
    }

    /// `thread/goal/set`, and keeps its answer.
    async fn set_goal(&self, mut change: Value) -> Result<(), Cause> {
        change["threadId"] = json!(self.native_id);
        let answer = self.request("thread/goal/set", change).await?;
        let goal = goal_from_codex(&answer["goal"]);
        let token = self.token;
        self.with(move |state| {
            if let Some(session) = state.sessions.get_mut(&token) {
                session.turns.goals.goal = Some(goal);
            }
        })
        .await
    }

    /// Whether a turn goes on with the goal of a run a restart cut off. Any other turn on a
    /// restart load means that run never took the goal over.
    async fn continues_restart_load(&self, turn: &TurnInput) -> Result<bool, Cause> {
        enum Load {
            None,
            End(RunId),
            Continue,
        }
        let token = self.token;
        let restarts = turn.restart_continuation_of_run_id.is_some();
        let run_id = turn.run_id.clone();
        let load = self
            .with(move |state| {
                let load = state
                    .sessions
                    .get(&token)
                    .and_then(|session| session.turns.goals.restart_load.as_ref());
                let ended = load.is_some_and(|load| load.ended);
                if ended || (!restarts && load.is_none_or(|load| load.run_id != run_id)) {
                    load.map_or(Load::None, |load| Load::End(load.run_id.clone()))
                } else {
                    Load::Continue
                }
            })
            .await?;
        match load {
            Load::None => Ok(false),
            Load::End(run_id) => {
                self.end_load(run_id.clone(), false).await?;
                // Only a failed pause of a stopped goal leaves the load in place. The goal can
                // still be active, so this turn does not start, and the next one pauses again.
                let kept = self
                    .with(move |state| {
                        state.sessions.get(&token).is_some_and(|session| {
                            session
                                .turns
                                .goals
                                .restart_load
                                .as_ref()
                                .is_some_and(|load| load.run_id == run_id)
                        })
                    })
                    .await?;
                if kept {
                    return Err(
                        "Codex did not pause the stopped goal; the new turn was not started."
                            .to_owned(),
                    );
                }
                Ok(false)
            }
            // A turn Codex started on load must stop before this one.
            Load::Continue => {
                self.read_unreported_goal().await?;
                Ok(true)
            }
        }
    }

    /// Answers a `/goal` message. Setting or resuming a goal starts its first turn with this
    /// run's settings, since a turn Codex starts on its own reuses the last turn's.
    async fn run_goal_command(
        &self,
        turn: TurnInput,
        command: GoalCommand,
        argument: String,
    ) -> Result<(), Cause> {
        if command == GoalCommand::Set {
            let length = argument.chars().count();
            if length > MAX_GOAL_CHARS {
                return Err(format!(
                    "The goal objective is {length} characters; Codex supports at most \
                     {MAX_GOAL_CHARS}. Shorten it and send /goal again. The current goal was not \
                     changed."
                ));
            }
        }
        let result = self.goal_control(Arc::new(turn), command, argument).await;
        let token = self.token;
        let released = self
            .with(move |state| {
                if let Some(session) = state.sessions.get_mut(&token)
                    && session.turns.goals.updates_held
                {
                    session.turns.goals.updates_held = false;
                    state.emit_goal_update(token, false);
                }
            })
            .await;
        result.and(released)
    }

    async fn goal_control(
        &self,
        input: Arc<TurnInput>,
        command: GoalCommand,
        argument: String,
    ) -> Result<(), Cause> {
        let token = self.token;
        self.set_provider_thread((*input.provider_thread).clone())
            .await?;
        let answer = self
            .request("thread/goal/get", json!({ "threadId": self.native_id }))
            .await?;
        let current = goal_from_codex(&answer["goal"]);
        let known = current.clone();
        self.with(move |state| state.record_goal(token, known))
            .await?;
        if command == GoalCommand::Show {
            let reply = current
                .as_ref()
                .map_or_else(|| "No goal is set.".to_owned(), describe);
            return self.complete_goal_command(input, Some(reply)).await;
        }
        self.with(move |state| {
            if let Some(session) = state.sessions.get_mut(&token) {
                session.turns.goals.paused_for_wake = false;
                session.turns.goals.restart_load = None;
            }
        })
        .await?;
        let no_goal = || Some("No goal is set.".to_owned());
        match command {
            GoalCommand::Clear => {
                let answer = self
                    .request("thread/goal/clear", json!({ "threadId": self.native_id }))
                    .await?;
                self.with(move |state| {
                    if let Some(session) = state.sessions.get_mut(&token) {
                        session.turns.goals.goal = Some(None);
                    }
                })
                .await?;
                let reply = if answer["cleared"] == true {
                    None
                } else {
                    no_goal()
                };
                self.complete_goal_command(input, reply).await
            }
            GoalCommand::Pause | GoalCommand::Resume if current.is_none() => {
                self.complete_goal_command(input, no_goal()).await
            }
            GoalCommand::Pause => {
                self.set_goal(json!({ "status": "paused" })).await?;
                self.complete_goal_command(input, None).await
            }
            GoalCommand::Set => {
                let objective = argument;
                self.with(move |state| {
                    if let Some(session) = state.sessions.get_mut(&token) {
                        session.turns.goals.updates_held = true;
                    }
                })
                .await?;
                if current.is_some() {
                    self.request("thread/goal/clear", json!({ "threadId": self.native_id }))
                        .await?;
                }
                // Kept paused until our turn starts, so Codex cannot start one first.
                self.set_goal(json!({ "objective": objective, "status": "paused" }))
                    .await?;
                // A bare objective gets echoed back, and "start this goal" gets a create_goal
                // call that Codex rejects because the goal already exists.
                let text = format!(
                    "This thread's goal is already set. Do not call create_goal. Start working \
                     on it now: {objective}"
                );
                let items = self
                    .input_items(&input.message, text, &input.model_selection.model)
                    .await?;
                self.activate_goal(input, items).await
            }
            GoalCommand::Resume => self.activate_goal(input, Vec::new()).await,
            GoalCommand::Show => Ok(()),
        }
    }

    /// Settles a `/goal` turn that never reaches Codex.
    async fn complete_goal_command(
        &self,
        input: Arc<TurnInput>,
        reply: Option<String>,
    ) -> Result<(), Cause> {
        let token = self.token;
        self.with(move |state| state.goal_command_turn(token, input, reply))
            .await
    }

    /// Starts a turn and then activates its paused goal; Stop cancels the activation.
    async fn activate_goal(&self, input: Arc<TurnInput>, items: Vec<Input>) -> Result<(), Cause> {
        let token = self.token;
        self.with(move |state| {
            if let Some(session) = state.sessions.get_mut(&token) {
                let goals = &mut session.turns.goals;
                let wake_objective = std::mem::take(&mut goals.paused_for_wake)
                    .then(|| goals.goal.iter().flatten().next())
                    .flatten()
                    .map(|goal| goal.objective.clone());
                goals.activation = Some(Activation {
                    stopped: false,
                    wake_objective,
                });
            }
        })
        .await?;
        let result = self.start_and_activate(input, items).await;
        let failed = result.is_err();
        let ended = self
            .with(move |state| {
                let Some(session) = state.sessions.get_mut(&token) else {
                    return;
                };
                let goals = &mut session.turns.goals;
                let activation = goals.activation.take();
                if failed
                    && let Some(activation) = activation
                    && !activation.stopped
                    && let Some(Some(goal)) = &goals.goal
                    && goal.status == GoalStatus::Paused
                    && Some(&goal.objective) == activation.wake_objective.as_ref()
                {
                    goals.paused_for_wake = true;
                    state.emit_goal_update(token, false);
                }
                let active = state
                    .sessions
                    .get(&token)
                    .is_some_and(|session| session.turns.goals.is_active());
                if !active {
                    state.release_goal_hold(token);
                }
            })
            .await;
        result.and(ended)
    }

    async fn start_and_activate(
        &self,
        input: Arc<TurnInput>,
        items: Vec<Input>,
    ) -> Result<(), Cause> {
        let token = self.token;
        let goal_of = move |state: &mut State| {
            state.sessions.get(&token).map(|session| {
                let goals = &session.turns.goals;
                (
                    goals.goal.clone().flatten(),
                    goals.activation.as_ref().is_none_or(|a| a.stopped),
                )
            })
        };
        let before = self.with(goal_of).await?.and_then(|(goal, _)| goal);
        self.apply_thread_name(input.app_thread.title.clone()).await;
        self.start_native(input, items, false, None).await?;
        let Some((after, stopped)) = self.with(goal_of).await? else {
            return Ok(());
        };
        // A blocked update can land while the first turn starts; do not force active. A goal
        // blocked before `/goal resume` is the one the user asked to reactivate.
        let blocked =
            after != before && after.is_some_and(|goal| goal.status == GoalStatus::Blocked);
        if stopped || blocked {
            return Ok(());
        }
        self.set_goal(json!({ "status": "active" })).await?;
        if self
            .with(goal_of)
            .await?
            .is_some_and(|(_, stopped)| stopped)
        {
            self.set_goal(json!({ "status": "paused" })).await?;
        }
        Ok(())
    }

    // Steering

    async fn steer_turn(&self, input: &SteerInput) -> Result<(), Cause> {
        let token = self.token;
        let target = loop {
            let id = input.provider_turn_id.clone();
            match self
                .with(move |state| state.steer_target(token, &id))
                .await?
            {
                SteerTarget::Wait(changed) => changed.await.unwrap_or_default(),
                SteerTarget::Turn(target) => break target,
                SteerTarget::None => {
                    return Err(format!(
                        "Provider turn {} is not active and cannot be steered.",
                        input.provider_turn_id.as_str()
                    ));
                }
            }
        };
        if let Some(selection) = &input.model_selection {
            self.apply_service_tier(selection).await;
        }
        let message = input.message.clone();
        let mut items = self
            .input_items(&message, message.text.clone(), &target.model)
            .await?;
        // turn/steer takes no context, so notes the thread has not been sent go as quoted
        // input, the way a compaction restores them.
        let unsent: Vec<(String, String)> = input
            .app_context
            .iter()
            .filter(|note| {
                target
                    .context
                    .as_ref()
                    .and_then(|context| context.get(&note.key))
                    .is_none_or(|entry| entry["value"] != note.text)
            })
            .map(|note| (note.key.clone(), note.text.clone()))
            .collect();
        let notes = unsent
            .iter()
            .map(|(key, text)| Input::Text(format!("<external_{key}>{text}</external_{key}>")));
        items.splice(0..0, notes.collect::<Vec<_>>());
        // Registered before sending: Codex can record the steer before it answers.
        let turn_id = target.turn_id.clone();
        let run_id = input.run_id.clone();
        let registered = Arc::new(message.clone());
        self.with(move |state| state.register_steer(&turn_id, run_id, registered))
            .await?;
        let sent = match self.codex() {
            Ok(codex) => codex
                .steer(
                    &target.native_thread_id,
                    &target.turn_id,
                    items,
                    message.message_id.as_str(),
                )
                .await
                .map_err(text_of),
            Err(error) => Err(error),
        };
        if let Err(error) = sent {
            let turn_id = target.turn_id.clone();
            let run_id = input.run_id.clone();
            let id = message.message_id.clone();
            let status = if input.requeued_if_unread {
                SteerStatus::Cancelled
            } else {
                SteerStatus::Completed
            };
            self.with(move |state| state.drop_steer(&turn_id, run_id, &id, status))
                .await?;
            return Err(error);
        }
        if !unsent.is_empty() {
            self.with(move |state| {
                if let Some(session) = state.sessions.get_mut(&token) {
                    let context = session.context.get_or_insert_with(Default::default);
                    for (key, text) in unsent {
                        context.insert(key, json!({ "kind": "untrusted", "value": text }));
                    }
                }
            })
            .await?;
        }
        Ok(())
    }

    /// Changes the speed of the thread's running turn. A shared ChatGPT plan has none.
    async fn apply_service_tier(&self, selection: &ModelSelection) {
        if self.shared.config.subscription_sharing {
            return;
        }
        let Some(tier) = service_tier(selection) else {
            return;
        };
        let params = json!({ "threadId": self.native_id, "serviceTier": tier });
        if let Err(error) = self.request("thread/settings/update", params).await {
            tracing::warn!(%error, "the Codex service tier was not changed");
            return;
        }
        let native_id = self.native_id.clone();
        // A process that ended has no turn left to mark.
        let _ = self
            .with(move |state| {
                for turn in state.turns.values_mut() {
                    if turn.is_active() && turn.native_thread_id == native_id {
                        turn.service_tier = Some(tier.clone());
                    }
                }
            })
            .await;
    }

    // Stopping

    async fn stop(
        &self,
        provider_turn_id: &ProviderTurnId,
        restart: bool,
    ) -> Result<(), StopError> {
        let token = self.token;
        let pause = self
            .with(move |state| {
                let Some(session) = state.sessions.get_mut(&token) else {
                    return false;
                };
                let goals = &mut session.turns.goals;
                goals.stops += 1;
                if let Some(activation) = &mut goals.activation {
                    activation.stopped = true;
                }
                goals.is_active()
            })
            .await?;
        if pause {
            // Leaves time to interrupt the turn even if Codex never confirms the pause.
            match tokio::time::timeout(STOP_PAUSE, self.set_goal(json!({ "status": "paused" })))
                .await
            {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(%error, "pausing the Codex goal failed"),
                Err(_) => tracing::warn!("pausing the Codex goal timed out"),
            }
        }
        let result = self.stop_turns(provider_turn_id, restart).await;
        self.with(move |state| {
            if let Some(session) = state.sessions.get_mut(&token) {
                session.turns.goals.stops = session.turns.goals.stops.saturating_sub(1);
            }
        })
        .await?;
        result
    }

    async fn stop_turns(
        &self,
        provider_turn_id: &ProviderTurnId,
        restart: bool,
    ) -> Result<(), StopError> {
        let token = self.token;
        let deadline = Instant::now() + STOP_CONFIRM;
        let mut restart = restart;
        let mut stopped_retry = false;
        let joined_stop;
        let targets = loop {
            let id = provider_turn_id.clone();
            match self
                .with(move |state| state.stop_targets(token, &id, restart))
                .await?
            {
                StopPlan::Wait {
                    changed,
                    held,
                    children,
                } => {
                    // Whatever the retry comes to, this Stop ends it: finding nothing left to
                    // interrupt afterwards is success.
                    stopped_retry = true;
                    restart |= held;
                    self.stop_children(children).await?;
                    if tokio::time::timeout_at(deadline, changed).await.is_err() {
                        // The retry was sent: its turn is stopped as soon as Codex names it.
                        self.with(move |state| state.stop_next_turn(token)).await?;
                        return Err(StopError::Timeout);
                    }
                }
                StopPlan::Targets {
                    targets,
                    held,
                    joined,
                } => {
                    restart |= held;
                    joined_stop = joined;
                    break targets;
                }
            }
        };
        if targets.is_empty() {
            if restart || stopped_retry {
                return Ok(());
            }
            return Err(StopError::Failed(format!(
                "Provider turn {} is not active and cannot be interrupted.",
                provider_turn_id.as_str()
            )));
        }
        let codex = self.codex()?;
        let mut pending = Vec::new();
        let mut refused = None;
        let mut refused_start = false;
        let mut commands = Vec::new();
        let mut stops = Vec::new();
        for target in targets {
            commands.extend(
                target
                    .processes
                    .iter()
                    .map(|process| (target.native_thread_id.clone(), process.clone())),
            );
            stops.push(target.turn_id.clone());
            let Some(mut waits) = target.active else {
                continue;
            };
            // A turn Codex has queued can only be interrupted once it started.
            let queued = waits.started.is_some();
            if let Some(mut started) = waits.started.take()
                && tokio::time::timeout_at(deadline, &mut started)
                    .await
                    .is_err()
            {
                pending.push(Pending {
                    native_thread_id: target.native_thread_id,
                    turn_id: target.turn_id,
                    started: Some(started),
                    done: waits.done,
                });
                continue;
            }
            if let Err(error) = self
                .interrupt_turn(&codex, &target.native_thread_id, &target.turn_id)
                .await
            {
                refused = Some(error);
                if queued {
                    // The turn still has to report its end.
                    refused_start = true;
                } else {
                    continue;
                }
            }
            pending.push(Pending {
                native_thread_id: target.native_thread_id,
                turn_id: target.turn_id,
                started: None,
                done: waits.done,
            });
        }
        let asked = commands.clone();
        let (survived, survivors) = terminate(&codex, commands).await;
        if let Some(error) = refused {
            // Codex refused: the turns are settled, unless one still has to report its end.
            if refused_start && !joined_stop {
                self.settle_later(pending, stops, asked, survivors);
            } else if !joined_stop {
                self.finish_stop(stops, asked, survivors).await?;
            }
            return Err(StopError::Failed(error));
        }
        // Only ends that Codex reports confirm the stop.
        let mut unconfirmed = Vec::new();
        for mut turn in pending {
            let ended = turn.started.is_none()
                && tokio::time::timeout_at(deadline, &mut turn.done)
                    .await
                    .is_ok();
            if !ended {
                unconfirmed.push(turn);
            }
        }
        if unconfirmed.is_empty() {
            self.finish_stop(stops, asked, survivors).await?;
            return match survived {
                Some(error) => Err(StopError::Failed(error)),
                None => Ok(()),
            };
        }
        self.settle_later(unconfirmed, stops, asked, survivors);
        Err(StopError::Timeout)
    }

    /// Codex may still be working, so these turns stay open and marked as stopping. Whatever
    /// ends them later settles the rest of this Stop.
    fn settle_later(
        &self,
        unconfirmed: Vec<Pending>,
        stops: Vec<String>,
        asked: Commands,
        survivors: Commands,
    ) {
        let session = self.clone();
        tokio::spawn(async move {
            for mut turn in unconfirmed {
                if let Some(started) = turn.started.take()
                    && started.await.is_ok()
                    && let Ok(codex) = session.codex()
                    && let Err(error) = session
                        .interrupt_turn(&codex, &turn.native_thread_id, &turn.turn_id)
                        .await
                {
                    tracing::warn!(%error, "a late Codex stop failed");
                }
                // A dropped sender means the turn is gone.
                let _ = turn.done.await;
            }
            if let Err(error) = session.finish_stop(stops, asked, survivors).await {
                tracing::debug!(%error, "a late Codex stop had nothing to settle");
            }
        });
    }

    /// Interrupts subagent turns and ends their commands; their reports end them.
    async fn stop_children(&self, children: Vec<StopTarget>) -> Result<(), Cause> {
        if children.is_empty() {
            return Ok(());
        }
        let codex = self.codex()?;
        let mut commands = Vec::new();
        for child in children {
            if let Err(error) = self
                .interrupt_turn(&codex, &child.native_thread_id, &child.turn_id)
                .await
            {
                tracing::warn!(%error, "a Codex subagent was not stopped");
            }
            commands.extend(
                child
                    .processes
                    .into_iter()
                    .map(|process| (child.native_thread_id.clone(), process)),
            );
        }
        if let (Some(error), _) = terminate(&codex, commands).await {
            tracing::warn!(%error, "a subagent's command survived the stop");
        }
        Ok(())
    }

    /// `turn/interrupt`. A turn that ended meanwhile needs none.
    async fn interrupt_turn(
        &self,
        codex: &Codex,
        native_thread_id: &str,
        turn_id: &str,
    ) -> Result<(), Cause> {
        let Err(error) = codex.request_interrupt(native_thread_id, turn_id).await else {
            return Ok(());
        };
        let id = turn_id.to_owned();
        let active = self
            .with(move |state| state.turns.get(&id).is_some_and(Turn::is_active))
            .await?;
        if active { Err(text_of(error)) } else { Ok(()) }
    }

    /// Ends what Stop reached: turns still open end as interrupted, and so do the commands of
    /// settled ones.
    async fn finish_stop(
        &self,
        targets: Vec<String>,
        asked: Commands,
        survivors: Commands,
    ) -> Result<(), Cause> {
        let token = self.token;
        let (late, mut commands) = self
            .with(move |state| state.settle_stop(token, &targets, &survivors))
            .await?;
        let codex = self.codex()?;
        for target in late {
            if let Err(error) = codex
                .request_interrupt(&target.native_thread_id, &target.turn_id)
                .await
            {
                tracing::debug!(%error, "a late Codex turn was not interrupted");
            }
            commands.extend(
                target
                    .processes
                    .into_iter()
                    .map(|process| (target.native_thread_id.clone(), process)),
            );
        }
        let mut seen: HashSet<(String, String)> = asked.into_iter().collect();
        commands.retain(|command| seen.insert(command.clone()));
        match terminate(&codex, commands).await.0 {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    // Closing

    async fn shut(&self, archive: bool) -> Result<(), Cause> {
        let token = self.token;
        let running = self.with(move |state| state.running_work(token)).await?;
        if let Ok(codex) = self.codex() {
            let mut commands = Vec::new();
            for work in running {
                if work.active
                    && let Err(error) = codex
                        .request_interrupt(&work.native_thread_id, &work.turn_id)
                        .await
                {
                    tracing::debug!(%error, "a closing Codex turn was not interrupted");
                }
                commands.extend(
                    work.processes
                        .into_iter()
                        .map(|process| (work.native_thread_id.clone(), process)),
                );
            }
            if let Some(error) = terminate(&codex, commands).await.0 {
                tracing::warn!(%error, "a command survived closing its Codex thread");
            }
            // Archiving unloads the thread too. One without a turn has nothing to archive.
            let archived = archive
                && (codex.archive_thread(&self.native_id).await)
                    .inspect_err(|error| tracing::warn!(%error, "Codex did not archive the thread"))
                    .is_ok();
            // Lets the app-server unload the thread and its MCP servers.
            if !archived && let Err(error) = codex.unsubscribe_thread(&self.native_id).await {
                tracing::debug!(%error, "Codex did not unload the thread");
            }
        }
        self.with(move |state| state.end_session(token)).await
    }

    async fn end(&self, archive: bool) -> ProviderResult<()> {
        match self.shut(archive).await {
            // A process that already ended has closed every session.
            Err(cause) if !self.process.is_gone() => Err(failed(
                ProviderErrorKind::CloseSession,
                format!("Failed to close codex provider session {}.", self.native_id),
                cause,
            )),
            _ => Ok(()),
        }
    }

    // History

    async fn history(&self) -> Result<History, Cause> {
        let answer = self
            .request(
                "thread/read",
                json!({ "threadId": self.native_id, "includeTurns": false }),
            )
            .await?;
        let thread = &answer["thread"];
        Ok(History {
            paginated: thread["historyMode"] == "paginated",
            loaded: thread["status"]["type"] != "notLoaded",
            cwd: thread["cwd"].as_str().map(str::to_owned),
        })
    }

    /// Stops the subagents still running: they can outlive the turn that started them, and
    /// would go on working in the restored workspace.
    async fn stop_subagents(&self) -> Result<(), Cause> {
        let token = self.token;
        let mut stopped = HashSet::new();
        loop {
            let seen = stopped.clone();
            let running = self
                .with(move |state| state.running_subagents(token, &seen))
                .await?;
            if running.is_empty() {
                break;
            }
            let codex = self.codex()?;
            let interrupt = async {
                for work in &running {
                    self.interrupt_turn(&codex, &work.native_thread_id, &work.turn_id)
                        .await?;
                }
                Ok::<_, Cause>(())
            };
            let confirmed = tokio::time::timeout(STOP_CONFIRM, interrupt).await;
            let ids: Vec<String> = running.iter().map(|work| work.turn_id.clone()).collect();
            let failure = match confirmed {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error),
                Err(_) => Some(
                    "Codex did not confirm stopping the thread's running subagents within 10 \
                     seconds; rollback was not applied."
                        .to_owned(),
                ),
            };
            if let Some(error) = failure {
                self.with(move |state| state.unmark_interrupting(&ids))
                    .await?;
                return Err(error);
            }
            // Codex leaves a turn's commands running after turn/interrupt.
            let commands = running
                .iter()
                .flat_map(|work| {
                    work.processes
                        .iter()
                        .map(|process| (work.native_thread_id.clone(), process.clone()))
                })
                .collect();
            if let Some(error) = terminate(&codex, commands).await.0 {
                self.with(move |state| state.unmark_interrupting(&ids))
                    .await?;
                return Err(error);
            }
            stopped.extend(ids.iter().cloned());
            self.with(move |state| {
                let now = state.now();
                for id in &ids {
                    state.finalize_turn(id, Finish::new(TurnStatus::Interrupted, now));
                }
                state.unmark_interrupting(&ids);
            })
            .await?;
        }
        Ok(())
    }

    async fn rewind(
        &self,
        target: RollbackTarget,
        turns: Vec<OrchestrationV2ProviderTurn>,
    ) -> Result<OrchestrationV2ProviderThread, Cause> {
        let mut thread = self.provider_thread().await?;
        let native = self.native_id.clone();
        let (reverted, head) = match &target {
            RollbackTarget::ThreadStart { .. } => (
                turns.iter().filter(|turn| is_terminal(turn)).collect(),
                None,
            ),
            RollbackTarget::ProviderTurn { provider_turn, .. } => {
                if provider_turn.provider_thread_id != thread.id {
                    return Err(format!(
                        "Cannot roll back Codex thread {} to provider turn {}: target turn \
                         belongs to provider thread {}.",
                        thread.id.as_str(),
                        provider_turn.id.as_str(),
                        provider_turn.provider_thread_id.as_str()
                    ));
                }
                let after = turns_after(&turns, &provider_turn.id).ok_or_else(|| {
                    format!(
                        "Cannot roll back Codex thread {} to provider turn {}: target turn was \
                         not found in durable provider turn history.",
                        thread.id.as_str(),
                        provider_turn.id.as_str()
                    )
                })?;
                (after, provider_turn.native_turn_ref.clone())
            }
        };
        let reverted: Vec<&OrchestrationV2ProviderTurn> = reverted;
        thread.native_conversation_head_ref = head.clone();
        thread.status = OrchestrationV2ProviderThreadStatus::Idle;
        if reverted.is_empty() {
            self.set_provider_thread(thread.clone()).await?;
            return Ok(thread);
        }
        let kept = head.and_then(|head| head.native_id);
        let dropped: Vec<String> = reverted
            .iter()
            .filter_map(|turn| turn.native_turn_ref.as_ref()?.native_id.clone())
            .collect();
        if kept.is_none() && dropped.is_empty() {
            return Err(format!(
                "Cannot roll back Codex thread {native}: no recorded native turn IDs are \
                 available for the turns being removed."
            ));
        }
        self.stop_subagents().await?;
        let history = self.history().await?;
        if !history.paginated {
            return Err(format!(
                "Cannot roll back Codex thread {native}: the thread uses legacy history, which \
                 Codex 0.156 cannot revert."
            ));
        }
        let codex = self.codex()?;
        // thread/revert needs the thread loaded, with its saved model and folder.
        if !history.loaded {
            let config = codex.read_config(history.cwd.as_deref()).await;
            let names = config
                .map(|config| ServerNames::read(&config.raw))
                .unwrap_or_default();
            let mcp = self.shared.host.mcp_session(&self.thread_id).await;
            let options = thread_options(Load {
                thread_id: Some(self.thread_id.as_str()),
                mcp: mcp.as_ref(),
                names: &names,
                policy: None,
                selection: None,
                models: &[],
                background_compaction: self
                    .shared
                    .env
                    .settings
                    .settings()
                    .background_compaction_enabled,
            });
            let resuming = self.process.resuming();
            let resumed = codex
                .resume_thread(&native, &options)
                .await
                .map_err(text_of)?;
            drop(resuming);
            self.with(move |state| state.thread_resumed(&resumed))
                .await?;
        }
        let updated = match &kept {
            Some(kept) => codex.revert_after(&native, kept, reverted.len()).await,
            None => codex.revert_known(&native, &dropped).await,
        }
        .map_err(text_of)?;
        thread.native_thread_ref = Some(strong_ref(&self.shared.driver, &native));
        thread.updated_at = super::open::seconds(updated, self.shared.env.clock.now());
        let token = self.token;
        let record = thread.clone();
        self.with(move |state| {
            state.usage.remove(&native);
            if let Some(session) = state.sessions.get_mut(&token) {
                session.provider_thread = record;
            }
        })
        .await?;
        Ok(thread)
    }

    async fn branch(&self, input: ForkInput) -> Result<OrchestrationV2ProviderThread, Cause> {
        let session_id = self.provider_thread().await?.provider_session_id;
        let source = input.source_provider_thread.clone();
        let native_source = source
            .native_thread_ref
            .as_ref()
            .and_then(|native| native.native_id.clone())
            .ok_or_else(|| {
                format!(
                    "Provider thread {} has no native thread id.",
                    source.id.as_str()
                )
            })?;
        // Codex's lastTurnId is inclusive and omits later turns atomically, so it is preferred
        // over reverting the copy.
        let mut last_turn = None;
        let mut drop = 0;
        if let Some(boundary) = &input.provider_turn_id {
            let turns: Vec<OrchestrationV2ProviderTurn> = input
                .source_turns
                .iter()
                .filter(|turn| turn.provider_thread_id == source.id)
                .cloned()
                .collect();
            let after = turns_after(&turns, boundary).ok_or_else(|| {
                format!(
                    "Cannot fork Codex thread from provider turn {}: source turn was not found \
                     in provider thread {}.",
                    boundary.as_str(),
                    source.id.as_str()
                )
            })?;
            last_turn = turns
                .iter()
                .find(|turn| turn.id == *boundary)
                .and_then(|turn| turn.native_turn_ref.as_ref()?.native_id.clone());
            if last_turn.is_none() {
                drop = after.len();
            }
        }
        let codex = self.codex()?;
        let cwd = input
            .runtime_policy
            .as_ref()
            .and_then(|policy| policy.cwd.as_deref());
        let names = codex
            .read_config(cwd)
            .await
            .map(|config| ServerNames::read(&config.raw))
            .unwrap_or_default();
        let background = self
            .shared
            .env
            .settings
            .settings()
            .background_compaction_enabled;
        let mcp = self.shared.host.mcp_session(&input.target_thread_id).await;
        let models = self.shared.host.models();
        let options = thread_options(Load {
            thread_id: Some(input.target_thread_id.as_str()),
            mcp: mcp.as_ref(),
            names: &names,
            policy: input.runtime_policy.as_ref(),
            selection: input.model_selection.as_ref(),
            models: &models,
            background_compaction: background,
        });
        let fork = codex
            .fork_thread(&native_source, last_turn.as_deref(), &options)
            .await
            .map_err(text_of)?;
        if drop > 0 {
            let copy = Self {
                native_id: fork.id.clone(),
                ..self.clone()
            };
            if !copy.history().await?.paginated {
                return Err(format!(
                    "Cannot fork Codex thread {} at provider turn {}: the source turn has no \
                     native Codex turn reference, and the forked thread uses legacy history \
                     which Codex 0.156 cannot revert.",
                    native_source,
                    input
                        .provider_turn_id
                        .as_ref()
                        .map_or("", ProviderTurnId::as_str)
                ));
            }
            codex.revert_turns(&fork.id, drop).await.map_err(text_of)?;
        }
        let now = self.shared.env.clock.now();
        let at = |at: Option<i64>| seconds(at, now);
        let driver = &self.shared.driver;
        let mut from = json!({ "providerThreadId": source.id });
        if let Some(turn) = &input.provider_turn_id {
            from["providerTurnId"] = json!(turn);
        }
        forked_thread(json!({
            "id": ids::provider_thread(driver, None, &fork.id),
            "driver": driver,
            "providerInstanceId": self.shared.config.instance_id,
            "providerSessionId": session_id,
            "appThreadId": input.target_thread_id,
            "ownerNodeId": input.owner_node_id,
            "nativeThreadRef": strong_ref(driver, &fork.id),
            "nativeConversationHeadRef": null,
            "status": "idle",
            "firstRunOrdinal": null,
            "lastRunOrdinal": null,
            "handoffIds": [],
            "forkedFrom": from,
            "createdAt": at(fork.created_at),
            "updatedAt": at(fork.updated_at),
        }))
        .map_err(text_of)
    }
}

/// What a turn start read before it was marked pending.
struct Prepared {
    mcp: Option<super::super::mcp::McpSession>,
    models: Vec<vanish_contracts::ServerProviderModel>,
    summary: Option<String>,
}

struct History {
    paginated: bool,
    loaded: bool,
    cwd: Option<String>,
}

/// A turn of a run that Codex ran to an end: `/goal` control turns never reached it.
fn is_terminal(turn: &OrchestrationV2ProviderTurn) -> bool {
    turn.native_turn_ref.is_some()
        && matches!(
            turn.status,
            TurnStatus::Completed
                | TurnStatus::Interrupted
                | TurnStatus::Failed
                | TurnStatus::Cancelled
        )
}

fn turns_after<'a>(
    turns: &'a [OrchestrationV2ProviderTurn],
    boundary: &ProviderTurnId,
) -> Option<Vec<&'a OrchestrationV2ProviderTurn>> {
    let ordinal = turns.iter().find(|turn| turn.id == *boundary)?.ordinal;
    Some(
        turns
            .iter()
            .filter(|turn| turn.ordinal > ordinal && is_terminal(turn))
            .collect(),
    )
}

/// Ends the commands; gives the first failure and the commands that still run.
async fn terminate(codex: &Codex, commands: Commands) -> (Option<Cause>, Commands) {
    let mut survivors = Vec::new();
    for (thread, process) in commands {
        if codex.terminate(&thread, &process).await.is_err() {
            survivors.push((thread, process));
        }
    }
    // A command that outlived the first try gets a second one once the others are gone.
    let mut failure = None;
    let mut running = Vec::new();
    for (thread, process) in survivors {
        if let Err(error) = codex.terminate(&thread, &process).await {
            failure.get_or_insert_with(|| text_of(error));
            running.push((thread, process));
        }
    }
    (failure, running)
}

enum SteerTarget {
    /// The turn is about to be replaced: ask again after.
    Wait(oneshot::Receiver<()>),
    Turn(Steerable),
    None,
}

struct Steerable {
    turn_id: String,
    native_thread_id: String,
    model: String,
    context: Option<serde_json::Map<String, Value>>,
}

enum StopPlan {
    /// A retry is between two native turns: ask again after.
    Wait {
        changed: oneshot::Receiver<()>,
        held: bool,
        /// Subagent turns of the run that work already.
        children: Vec<StopTarget>,
    },
    Targets {
        targets: Vec<StopTarget>,
        /// A run that waited for its next goal turn was settled.
        held: bool,
        /// An earlier Stop of one of these turns is still unconfirmed.
        joined: bool,
    },
}

struct StopTarget {
    turn_id: String,
    native_thread_id: String,
    /// Commands it left running.
    processes: Vec<String>,
    active: Option<Waits>,
}

struct Waits {
    started: Option<oneshot::Receiver<()>>,
    done: oneshot::Receiver<()>,
}

struct Pending {
    native_thread_id: String,
    turn_id: String,
    /// Still to start before it can be interrupted.
    started: Option<oneshot::Receiver<()>>,
    done: oneshot::Receiver<()>,
}

/// A turn of the session and what it left running.
struct Work {
    turn_id: String,
    native_thread_id: String,
    active: bool,
    processes: Vec<String>,
}

enum StopError {
    Timeout,
    Failed(Cause),
}

impl From<Cause> for StopError {
    fn from(cause: Cause) -> Self {
        Self::Failed(cause)
    }
}

/// Keeps what Codex now calls the thread; a failed rename is forgotten, so that it is sent
/// again.
fn named(
    shared: &Shared,
    native_id: &str,
    name: String,
    renamed: &Result<(), vanish_codex::Error>,
) {
    match renamed {
        Ok(()) => {
            shared.thread_names().insert(native_id.to_owned(), name);
        }
        Err(error) => {
            tracing::debug!(%error, "Codex did not take the thread name");
            shared.thread_names().remove(native_id);
        }
    }
}

fn processes(turn: &Turn) -> Vec<String> {
    let running = turn.work.commands.values();
    running
        .filter_map(|command| command.process_id.clone())
        .chain(turn.work.stop_processes.iter().cloned())
        .collect()
}

fn work(turn: &Turn) -> Work {
    Work {
        turn_id: turn.native_id.clone(),
        native_thread_id: turn.native_thread_id.clone(),
        // One Codex was already told to stop is not told again.
        active: turn.is_active() && !turn.interrupting,
        processes: processes(turn),
    }
}

impl State {
    /// Sends the renames that waited for the resumes to end.
    pub(super) fn send_deferred_names(&mut self) {
        if self.is_resuming() {
            return;
        }
        for (token, name) in std::mem::take(&mut self.deferred_names) {
            let Some(session) = self.sessions.get(&token) else {
                continue;
            };
            let (codex, native_id) = (self.codex.clone(), session.native_id.clone());
            let shared = Arc::clone(&self.shared);
            self.spawn(async move {
                let renamed = codex.set_thread_name(&native_id, &name).await;
                named(&shared, &native_id, name, &renamed);
                Box::new(|_: &mut State| {}) as Job
            });
        }
    }

    fn clear_pending(&mut self, token: u64, input: &Arc<TurnInput>) {
        if let Some(session) = self.sessions.get_mut(&token)
            && session
                .turns
                .pending
                .as_ref()
                .is_some_and(|pending| Arc::ptr_eq(&pending.input, input))
        {
            session.turns.pending = None;
        }
    }

    /// One look before `turn/start`; see `CodexSession::start_native`.
    fn start_step(
        &mut self,
        token: u64,
        input: &Arc<TurnInput>,
        retrying: bool,
        restart_goal: bool,
        objective: Option<String>,
        has_prompt: bool,
    ) -> Result<Step, Cause> {
        let now = self.now();
        let session = self
            .sessions
            .get_mut(&token)
            .ok_or_else(|| "The Codex session is closed.".to_owned())?;
        if retrying {
            let continuation = session
                .turns
                .continuation
                .as_ref()
                .filter(|continuation| Arc::ptr_eq(&continuation.input, input));
            match continuation {
                Some(continuation) if continuation.retry.remaining(now).is_zero() => {
                    return Err(RETRY_EXPIRED.to_owned());
                }
                Some(continuation) if !continuation.stopped => {}
                _ => return Err(RETRY_STOPPED.to_owned()),
            }
        }
        if let Some(orphan) = &mut session.turns.orphan {
            let (waiter, ended) = oneshot::channel();
            orphan.waiters.push(waiter);
            return Ok(Step::Orphan(ended));
        }
        let goals = &session.turns.goals;
        let wanted = restart_goal
            .then(|| goals.goal.iter().flatten().next())
            .flatten()
            .filter(|goal| goal.status == GoalStatus::Active)
            .map(|goal| goal.objective.clone());
        if wanted != objective {
            return Ok(Step::Goal(wanted));
        }
        if let Some(pending) = &mut session.turns.pending {
            pending.has_prompt = has_prompt;
            pending.start_sent = true;
        }
        // Completion can forget a turn while turn/start is in flight.
        let previous = self
            .turns
            .values()
            .filter(|turn| turn.session == token)
            .map(|turn| (turn.native_id.clone(), turn.input.attempt_id.clone()))
            .collect();
        Ok(Step::Send(previous))
    }

    /// The answer to `turn/start`; `turn/started` may have registered the turn already.
    fn start_answered(
        &mut self,
        token: u64,
        turn: &vanish_codex::StartedTurn,
        input: &Arc<TurnInput>,
        previous: &HashMap<String, RunAttemptId>,
    ) -> Result<(), Cause> {
        let turn_id = turn.id.as_str();
        let attempt = previous
            .get(turn_id)
            .or_else(|| self.turns.get(turn_id).map(|turn| &turn.input.attempt_id));
        if attempt.is_some_and(|attempt| *attempt != input.attempt_id) {
            return Err(
                "Codex returned a turn belonging to an earlier run. Stop the existing turn \
                 before retrying this message."
                    .to_owned(),
            );
        }
        let ours = self
            .sessions
            .get(&token)
            .and_then(|session| session.turns.pending.as_ref())
            .is_some_and(|pending| Arc::ptr_eq(&pending.input, input));
        if ours {
            let started_at = super::open::seconds(turn.started_at, self.now());
            // A turn Codex has queued can only be interrupted once it reports the start.
            self.register_root_turn(token, turn_id, started_at, turn.started_at.is_some());
        }
        Ok(())
    }

    /// The empty turn that goes on from a failed one.
    pub(super) fn start_continuation(
        &mut self,
        token: u64,
        turn_id: String,
        input: Arc<TurnInput>,
        retry: Retry,
    ) {
        let now = self.now();
        let Some(process) = self.handle() else {
            return;
        };
        let Some(session) = self.sessions.get(&token) else {
            return;
        };
        let session = CodexSession::new(
            Arc::clone(&self.shared),
            process,
            token,
            session.thread_id.clone(),
            session.native_id.clone(),
        );
        let budget = retry.remaining(now);
        let (cancel, cancelled) = oneshot::channel();
        if let Some(continuation) = self
            .sessions
            .get_mut(&token)
            .and_then(|session| session.turns.continuation.as_mut())
        {
            continuation.cancel = Some(cancel);
        }
        self.spawn(async move {
            // A dropped sender is a continuation that is done with, not a Stop.
            let stop = async {
                if cancelled.await.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            let started = tokio::select! {
                started = session.start_native(input, Vec::new(), false, Some(budget)) => started,
                () = stop => Err(RETRY_STOPPED.to_owned()),
            };
            Box::new(move |state: &mut State| {
                if let Err(error) = started {
                    state.continuation_failed(token, &turn_id, &retry, &error);
                }
            }) as Job
        });
    }

    /// A `/goal` turn that only answers.
    fn goal_command_turn(&mut self, token: u64, input: Arc<TurnInput>, reply: Option<String>) {
        let now = self.now();
        let driver = self.shared.driver.clone();
        let Some(session) = self.sessions.get(&token) else {
            return;
        };
        let native_id = format!("goal-command:{}", input.attempt_id.as_str());
        let scope = TurnScope {
            driver: driver.clone(),
            thread_id: input.app_thread.id.clone(),
            run_id: Some(input.run_id.clone()),
            provider_thread_id: input.provider_thread.id.clone(),
            provider_turn_id: ids::provider_turn(&driver, &native_id),
            parent_node_id: input.root_node_id.clone(),
            root_node_id: input.root_node_id.clone(),
        };
        let mut turn = Turn::new(
            token,
            session.native_id.clone(),
            native_id.clone(),
            scope.clone(),
            Arc::clone(&input),
            Arc::new((*input.app_thread).clone()),
            (*input.provider_thread).clone(),
            input.provider_turn_ordinal,
            input.root_node_id.clone(),
            now,
        );
        turn.attempt_id = Some(input.attempt_id.clone());
        let mut record = turn.record(TurnStatus::Running);
        record.native_turn_ref = None;
        record.token_usage = None;
        let running = turn.record_update(record.clone());
        self.emit(token, running);
        self.emit_goal_update(token, false);
        if let Some(reply) = reply {
            let updates = turn.answer(&native_id, &reply, true, false, false, now);
            self.emit_all(token, updates);
        }
        record.status = TurnStatus::Completed;
        record.completed_at = Some(now);
        let completed = turn.record_update(record);
        self.emit(token, completed);
        let event = terminal(&scope, input.run_ordinal, TerminalStatus::Completed, None);
        self.emit_root_terminal(
            token,
            Terminal {
                terminal: event,
                scope,
                needs_quota_check: false,
                run_turns: vec![native_id],
            },
        );
    }

    fn steer_target(&mut self, token: u64, provider_turn_id: &ProviderTurnId) -> SteerTarget {
        let driver = self.shared.driver.clone();
        let Some(session) = self.sessions.get_mut(&token) else {
            return SteerTarget::None;
        };
        let (waiter, changed) = oneshot::channel();
        let names = |turns: &[String], last: &str| {
            turns
                .iter()
                .map(String::as_str)
                .chain([last])
                .any(|turn| ids::provider_turn(&driver, turn) == *provider_turn_id)
        };
        if let Some(hold) = &mut session.turns.goals.hold
            && names(&hold.run_turns, "")
        {
            hold.waiters.push(waiter);
            return SteerTarget::Wait(changed);
        }
        if let Some(continuation) = &mut session.turns.continuation
            && names(&continuation.run_turns, &continuation.turn_id)
        {
            continuation.waiters.push(waiter);
            return SteerTarget::Wait(changed);
        }
        let context = session.context.clone();
        let found = self
            .latest_turn(token, provider_turn_id)
            .filter(|turn| turn.is_active())
            .map(|turn| (turn.native_id.clone(), turn.backoff.is_some()));
        let Some((turn_id, backoff)) = found else {
            return SteerTarget::None;
        };
        let Some(turn) = self.turns.get_mut(&turn_id) else {
            return SteerTarget::None;
        };
        if backoff {
            turn.waiters.push(waiter);
            return SteerTarget::Wait(changed);
        }
        SteerTarget::Turn(Steerable {
            native_thread_id: turn.native_thread_id.clone(),
            model: turn
                .rerouted_model
                .clone()
                .unwrap_or_else(|| turn.input.model_selection.model.clone()),
            turn_id,
            context,
        })
    }

    fn steer_update(
        &mut self,
        turn: &str,
        run_id: RunId,
        message_id: vanish_contracts::MessageId,
        status: SteerStatus,
    ) {
        let Some(turn) = self.turns.get(turn) else {
            return;
        };
        let token = turn.session;
        let update = Update::SteerUpdated {
            driver: turn.scope.driver.clone(),
            thread_id: turn.scope.thread_id.clone(),
            run_id,
            message_id,
            status,
            at_prompt_start: None,
        };
        self.emit(token, update);
    }

    fn register_steer(&mut self, turn_id: &str, run_id: RunId, message: Arc<TurnMessage>) {
        let message_id = message.message_id.clone();
        if let Some(turn) = self.turns.get_mut(turn_id) {
            turn.steers.insert(message_id.as_str().to_owned(), message);
        }
        self.steer_update(turn_id, run_id, message_id, SteerStatus::Pending);
    }

    /// Codex did not take the steer: it no longer waits to be read.
    fn drop_steer(
        &mut self,
        turn_id: &str,
        run_id: RunId,
        message_id: &vanish_contracts::MessageId,
        status: SteerStatus,
    ) {
        let waiting = self
            .turns
            .get_mut(turn_id)
            .is_some_and(|turn| turn.steers.shift_remove(message_id.as_str()).is_some());
        if waiting {
            self.steer_update(turn_id, run_id, message_id.clone(), status);
        }
    }

    /// The turns Stop has to end: the run's latest, what hangs from it, and on a restart the
    /// settled turns that still have commands.
    fn stop_targets(
        &mut self,
        token: u64,
        provider_turn_id: &ProviderTurnId,
        restart: bool,
    ) -> StopPlan {
        let driver = self.shared.driver.clone();
        let mut held = false;
        let Some(session) = self.sessions.get_mut(&token) else {
            return StopPlan::Targets {
                targets: Vec::new(),
                held,
                joined: false,
            };
        };
        let native_id = session.native_id.clone();
        let names = |turn: &str| ids::provider_turn(&driver, turn) == *provider_turn_id;
        if let Some(continuation) = &mut session.turns.continuation
            && (continuation.run_turns.iter().any(|turn| names(turn))
                || names(&continuation.turn_id))
        {
            // A retry already sent is interrupted once it registers; one not sent never is.
            // Either way Stop ends the retry, also when Codex then refuses to start it.
            let sent = session
                .turns
                .pending
                .as_ref()
                .is_some_and(|pending| pending.start_sent);
            continuation.stopped = true;
            if !sent && let Some(cancel) = continuation.cancel.take() {
                // Nobody listens once the preparation ended by itself.
                let _ = cancel.send(());
            }
            let (waiter, changed) = oneshot::channel();
            continuation.waiters.push(waiter);
            // The run's subagents go on working meanwhile: stop them now.
            let mut run_turns = continuation.run_turns.clone();
            run_turns.push(continuation.turn_id.clone());
            let children = self.stop_descendants(token, &run_turns);
            return StopPlan::Wait {
                changed,
                held,
                children,
            };
        }
        let mut roots: Vec<String> = Vec::new();
        if session
            .turns
            .goals
            .hold
            .as_ref()
            .is_some_and(|hold| hold.run_turns.iter().any(|turn| names(turn)))
            && let Some(hold) = session.turns.goals.hold.take()
        {
            roots.extend(hold.run_turns.iter().cloned());
            self.settle_goal_hold(token, hold, TerminalStatus::Interrupted);
            held = true;
        }
        let restart = restart || held;
        if let Some(turn) = self.latest_turn(token, provider_turn_id) {
            roots.extend(turn.run_turns.iter().cloned());
            roots.push(turn.native_id.clone());
        }
        let mut targets: Vec<String> = self
            .turns
            .values()
            .filter(|turn| turn.session == token && turn.phase != Phase::Released)
            .filter(|turn| {
                (restart && turn.phase == Phase::Settled && turn.native_thread_id == native_id)
                    || roots.iter().any(|root| {
                        turn.native_id == *root || self.is_descendant(&turn.native_id, root)
                    })
            })
            .map(|turn| turn.native_id.clone())
            .collect();
        // The run's own turns are stopped before its subagents'.
        targets.sort_by_key(|id| !roots.contains(id));
        let mut found = Vec::with_capacity(targets.len());
        let mut waiting_retry = Vec::new();
        let mut joined = false;
        for id in targets {
            let Some(turn) = self.turns.get_mut(&id) else {
                continue;
            };
            joined |= turn.interrupting && turn.is_active();
            turn.interrupting = true;
            let mut active = None;
            if turn.is_active() && turn.backoff.is_some() {
                waiting_retry.push(id.clone());
            } else if turn.is_active() {
                let (done_sender, done) = oneshot::channel();
                turn.waiters.push(done_sender);
                let started = (!turn.started).then(|| {
                    let (sender, started) = oneshot::channel();
                    turn.start_waiters.push(sender);
                    started
                });
                active = Some(Waits { started, done });
            }
            found.push(StopTarget {
                turn_id: id,
                native_thread_id: turn.native_thread_id.clone(),
                processes: processes(turn),
                active,
            });
        }
        let now = self.now();
        for id in waiting_retry {
            // Nothing runs while a retry waits, so no report would end it.
            self.finalize_turn(&id, Finish::new(TurnStatus::Interrupted, now));
        }
        StopPlan::Targets {
            targets: found,
            held,
            joined,
        }
    }

    /// Ends what is left of the stopped turns; gives the subagent turns that started meanwhile.
    fn settle_stop(
        &mut self,
        token: u64,
        targets: &[String],
        survivors: &Commands,
    ) -> (Vec<StopTarget>, Commands) {
        let now = self.now();
        let mut late = Vec::new();
        // Commands that started while the turns were stopping, among others.
        let mut left = Vec::new();
        let mut stopped: Vec<String> = targets.to_vec();
        loop {
            let open: Vec<String> = self
                .turns
                .values()
                .filter(|turn| turn.session == token && turn.is_active())
                .filter(|turn| {
                    stopped.iter().any(|root| {
                        turn.native_id == *root || self.is_descendant(&turn.native_id, root)
                    })
                })
                .map(|turn| turn.native_id.clone())
                .collect();
            if open.is_empty() {
                break;
            }
            for id in open {
                if let Some(turn) = self.turns.get_mut(&id) {
                    turn.interrupting = true;
                    if !targets.contains(&id) {
                        late.push(StopTarget {
                            turn_id: id.clone(),
                            native_thread_id: turn.native_thread_id.clone(),
                            processes: processes(turn),
                            active: None,
                        });
                        stopped.push(id.clone());
                    }
                }
                self.finalize_turn(&id, Finish::new(TurnStatus::Interrupted, now));
            }
        }
        for id in &stopped {
            let Some(turn) = self.turns.get_mut(id) else {
                continue;
            };
            turn.interrupting = false;
            if turn.is_active() {
                continue;
            }
            left.extend(
                processes(turn)
                    .into_iter()
                    .map(|process| (turn.native_thread_id.clone(), process)),
            );
            // A command Codex could not end still runs: it stays, so that it shows and a
            // later Stop asks again.
            let ended: HashSet<String> = turn
                .work
                .commands
                .iter()
                .filter(|(_, command)| {
                    !command.process_id.as_ref().is_some_and(|process| {
                        survivors.contains(&(turn.native_thread_id.clone(), process.clone()))
                    })
                })
                .map(|(id, _)| id.clone())
                .collect();
            let mut updates = turn.end_commands(Status::Interrupted, now, Some(&ended));
            updates.extend(turn.end_tools(Status::Interrupted, now, true));
            updates.extend(turn.end_images(now));
            turn.work.commands.retain(|id, _| !ended.contains(id));
            turn.work.stop_processes.clear();
            turn.work.tools.clear();
            self.emit_all(token, updates);
            self.release_if_idle(id);
        }
        self.drop_released(token);
        (late, left)
    }

    fn unmark_interrupting(&mut self, turns: &[String]) {
        for id in turns {
            if let Some(turn) = self.turns.get_mut(id) {
                turn.interrupting = false;
                if !turn.is_active() {
                    turn.work.commands.clear();
                    turn.work.stop_processes.clear();
                    self.release_if_idle(id);
                }
            }
        }
    }

    fn running_work(&self, token: u64) -> Vec<Work> {
        self.turns
            .values()
            .filter(|turn| turn.session == token && turn.phase != Phase::Released)
            .map(work)
            .collect()
    }

    /// The running turns of the session's subagents, marked so that their ends wake nobody.
    fn running_subagents(&mut self, token: u64, stopped: &HashSet<String>) -> Vec<Work> {
        self.turns
            .values_mut()
            .filter(|turn| {
                turn.session == token
                    && turn.is_active()
                    && turn.subagent.is_some()
                    && !stopped.contains(&turn.native_id)
            })
            .map(|turn| {
                turn.interrupting = true;
                work(turn)
            })
            .collect()
    }

    /// Stops the session: its turns end, and it goes once its updates are delivered.
    /// Marks the active subagent turns under `run_turns` as stopping and returns them.
    fn stop_descendants(&mut self, token: u64, run_turns: &[String]) -> Vec<StopTarget> {
        let children: Vec<String> = self
            .turns
            .values()
            .filter(|turn| turn.session == token && turn.is_active() && !turn.interrupting)
            .filter(|turn| turn.subagent.is_some())
            .filter(|turn| {
                run_turns
                    .iter()
                    .any(|root| self.is_descendant(&turn.native_id, root))
            })
            .map(|turn| turn.native_id.clone())
            .collect();
        children
            .into_iter()
            .filter_map(|id| {
                let turn = self.turns.get_mut(&id)?;
                turn.interrupting = true;
                Some(StopTarget {
                    native_thread_id: turn.native_thread_id.clone(),
                    processes: processes(turn),
                    turn_id: id,
                    active: None,
                })
            })
            .collect()
    }

    fn end_session(&mut self, token: u64) {
        // The retry that waits for its next turn ends with the session.
        self.drop_continuation(token, RETRY_STOPPED);
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        if let Some(orphan) = session.turns.orphan.take() {
            for waiter in orphan.waiters {
                let _ = waiter.send(());
            }
        }
        let interrupting: Vec<String> = self
            .turns
            .values()
            .filter(|turn| turn.session == token && turn.interrupting && turn.is_active())
            .map(|turn| turn.native_id.clone())
            .collect();
        let now = self.now();
        for id in interrupting {
            self.finalize_turn(&id, Finish::new(TurnStatus::Interrupted, now));
        }
        self.close_stream(token);
    }

    /// Whether one of these native threads is the session's or one of its subagents'.
    fn has_thread(&self, token: u64, threads: &[String]) -> bool {
        let Some(session) = self.sessions.get(&token) else {
            return false;
        };
        threads
            .iter()
            .any(|thread| *thread == session.native_id || self.subagents.serves(thread, token))
    }

    fn has_background_work(&self, token: u64) -> bool {
        self.sessions
            .get(&token)
            .is_some_and(|session| session.turns.goals.hold.is_some())
            || self.subagents.has_running(token)
            || self.turns.values().any(|turn| {
                turn.session == token
                    && (!turn.work.commands.is_empty()
                        || !turn.work.tools.is_empty()
                        || turn.has_background_work())
            })
    }
}

impl ProviderSession for CodexSession {
    fn start_turn(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let message = format!(
                "Failed to start run {} on codex provider thread {}.",
                turn.run_id.as_str(),
                turn.provider_thread.id.as_str()
            );
            self.start(turn)
                .await
                .map_err(|cause| failed(ProviderErrorKind::TurnStart, message, cause))
        })
    }

    fn compact(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let message = format!(
                "Failed to start run {} on codex provider thread {}.",
                turn.run_id.as_str(),
                turn.provider_thread.id.as_str()
            );
            let token = self.token;
            let input = Arc::new(turn);
            let result = async {
                let pending = Arc::clone(&input);
                self.with(move |state| {
                    if let Some(session) = state.sessions.get_mut(&token) {
                        session.turns.pending = Some(PendingRoot {
                            input: pending,
                            has_prompt: false,
                            start_sent: true,
                        });
                    }
                })
                .await?;
                self.codex()?
                    .compact_thread(&self.native_id)
                    .await
                    .map_err(text_of)
            }
            .await;
            if result.is_err() {
                self.clear_pending(input).await;
            }
            result.map_err(|cause| failed(ProviderErrorKind::TurnStart, message, cause))
        })
    }

    fn steer(&self, input: SteerInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let message = async {
                let thread = self.provider_thread().await?;
                Ok::<_, Cause>(thread.id.as_str().to_owned())
            }
            .await
            .unwrap_or_default();
            self.steer_turn(&input).await.map_err(|cause| {
                let message = format!(
                    "Failed to steer active run {} on codex provider thread {message}.",
                    input.provider_turn_id.as_str()
                );
                failed(ProviderErrorKind::SteerRun, message, cause)
            })
        })
    }

    fn interrupt(
        &self,
        provider_turn_id: ProviderTurnId,
        request_runtime_restart: bool,
    ) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let id = provider_turn_id.as_str();
            // Only the caller's wait ends here; a Stop that still has to reach Codex goes on.
            let session = self.clone();
            let turn = provider_turn_id.clone();
            let stopping =
                tokio::spawn(async move { session.stop(&turn, request_runtime_restart).await });
            let stopped = match tokio::time::timeout(STOP_CONFIRM * 2, stopping).await {
                Ok(joined) => joined.unwrap_or_else(|error| Err(StopError::Failed(text_of(error)))),
                Err(_) => Err(StopError::Timeout),
            };
            stopped.map_err(|error| match error {
                StopError::Timeout => ProviderError::new(
                    ProviderErrorKind::InterruptTimeout,
                    format!(
                        "The codex provider did not confirm stopping turn {id} within {} ms.",
                        STOP_CONFIRM.as_millis()
                    ),
                ),
                StopError::Failed(cause) => failed(
                    ProviderErrorKind::Interrupt,
                    format!("Failed to interrupt codex provider turn {id}."),
                    cause,
                ),
            })
        })
    }

    fn respond(&self, answer: RequestAnswer) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let token = self.token;
            let request_id = answer.request_id.as_str().to_owned();
            let fail = |cause: Cause| {
                failed(
                    ProviderErrorKind::RuntimeRequestResponse,
                    format!("Failed to respond to codex runtime request {request_id}."),
                    cause,
                )
            };
            let reply = self
                .with(move |state| state.take_reply(token, answer))
                .await
                .map_err(&fail)??;
            let codex = self.codex().map_err(&fail)?;
            match reply.answer {
                Answer::Decision(decision) => codex.resolve_approval(&reply.native, decision).await,
                Answer::Questions(answers) => codex.answer_questions(&reply.native, answers).await,
            }
            .map_err(|error| fail(text_of(error)))?;
            if let Some((approval, turn_id)) = reply.remember
                && !self
                    .shared
                    .host
                    .remember_tool_approval(approval.clone())
                    .await
            {
                let id = request_id.clone();
                self.with(move |state| state.approval_not_saved(&turn_id, &id, &approval))
                    .await
                    .map_err(&fail)?;
            }
            Ok(())
        })
    }

    fn fork(
        &self,
        input: ForkInput,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        Box::pin(async move {
            let source = input.source_provider_thread.id.clone();
            self.branch(input).await.map_err(|cause| {
                let id = source.as_str();
                failed(
                    ProviderErrorKind::ForkThread,
                    format!("Failed to fork codex provider thread {id}."),
                    cause,
                )
            })
        })
    }

    fn rollback(
        &self,
        target: RollbackTarget,
        turns: Vec<OrchestrationV2ProviderTurn>,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        Box::pin(async move {
            let source = self.provider_thread().await.map(|thread| thread.id);
            self.rewind(target, turns).await.map_err(|cause| {
                let id = source.as_ref().map_or("", |id| id.as_str());
                failed(
                    ProviderErrorKind::RollbackThread,
                    format!("Failed to roll back codex provider thread {id}."),
                    cause,
                )
            })
        })
    }

    fn close(&self) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(self.end(false))
    }

    fn can_archive(&self) -> bool {
        true
    }

    fn close_and_archive(&self) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(self.end(true))
    }

    /// Loading the thread again takes Codex seconds, and the account's one process stays anyway.
    fn viewed_idle_timeout(&self) -> Option<Duration> {
        Some(Duration::from_mins(8))
    }

    fn releases_on_network_change(&self) -> bool {
        true
    }

    fn apply_model_selection(
        &self,
        selection: ModelSelection,
    ) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            self.apply_service_tier(&selection).await;
            Ok(())
        })
    }

    fn apply_title(&self, title: String) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            self.apply_thread_name(title).await;
            Ok(())
        })
    }

    fn start_mcp_sign_in(&self, server: String) -> BoxFuture<'_, ProviderResult<Option<String>>> {
        Box::pin(self.begin_mcp_sign_in(server))
    }

    fn complete_mcp_sign_in(
        &self,
        server: String,
        callback_url: String,
    ) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(self.finish_mcp_sign_in(server, callback_url))
    }

    fn reconnect_mcp_server(&self, server: String) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            // Codex connects the servers of all its threads again.
            let reloaded = self.request("config/mcpServer/reload", Value::Null).await;
            reloaded
                .map(drop)
                .map_err(|_| sign_in::refused(sign_in::not_reconnected(&server)))
        })
    }

    fn inject_history(&self, context: String) -> BoxFuture<'_, ProviderResult<bool>> {
        Box::pin(async move {
            let fail = |cause: Cause| {
                failed(
                    ProviderErrorKind::Protocol,
                    "codex provider protocol error: Failed to inject historical context."
                        .to_owned(),
                    cause,
                )
            };
            let params = json!({
                "threadId": self.native_id,
                "items": [{
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": context }],
                }],
            });
            let codex = self.codex().map_err(fail)?;
            match codex.request("thread/inject_items", params).await {
                Ok(_) => Ok(true),
                // Only an unknown method surely changed nothing.
                Err(error) if error.is_method_not_found() => Ok(false),
                Err(error) => Err(fail(text_of(error))),
            }
        })
    }

    fn end_restart_load(&self, run_id: RunId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Err(error) = self.end_load(run_id, true).await {
                tracing::debug!(%error, "the restart load was not ended");
            }
        })
    }

    fn retry_restart_load(&self, run_id: RunId, retry_run_id: RunId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let token = self.token;
            // A closed session has no load.
            let _ = self
                .with(move |state| {
                    if let Some(session) = state.sessions.get_mut(&token)
                        && let Some(load) = &mut session.turns.goals.restart_load
                        && load.run_id == run_id
                        && !load.ended
                    {
                        *load = RestartLoad {
                            run_id: retry_run_id,
                            ended: false,
                        };
                    }
                })
                .await;
        })
    }

    fn has_pending_background_work(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            let token = self.token;
            let pending = self
                .with(move |state| state.has_background_work(token))
                .await
                .unwrap_or(false);
            if pending {
                return true;
            }
            let workers = self.shared.host.shell_worker_threads().await;
            !workers.is_empty()
                && self
                    .with(move |state| state.has_thread(token, &workers))
                    .await
                    .unwrap_or(false)
        })
    }

    fn background_tasks_end_with_process(&self) -> bool {
        true
    }
}
