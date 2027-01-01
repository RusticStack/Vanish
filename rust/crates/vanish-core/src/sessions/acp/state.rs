//! Everything known about one session, owned by [`super::process`].

mod terminals;

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use vanish_acp::{
    Agent, Disposition, Form, Incoming, OwnMcpTools, RpcError, SessionInfo,
    is_forwarded_child_call, is_housekeeping, permission_disposition, question, read_text_file,
};
use vanish_contracts::{
    ModelSelection, OrchestrationV2ProviderFailureClass, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderThreadStatus, OrchestrationV2TurnItemStatus, ProviderSessionId,
    ProviderTurnId, ThreadId,
};

use super::Shared;
use super::background::Background;
use super::failure::{self, Aftermath};
use super::input::{Memory, Message};
use super::late::{self, Late, MAX_REQUESTS};
use super::plans::Plans;
use super::reads::Reads;
use super::records::{Records, read};
use super::requests::{Asked, Place, cancelled, selected};
use super::settings;
use super::swarm;
use super::turns::{Around, End, Expired, Sent, Turn};
use super::usage;
use crate::model::{
    ContinuationRequest, ProviderResult, RequestAnswer, RuntimePolicy, SteerInput, SteerStatus,
    TerminalStatus, TurnInput, Update,
};
use crate::sessions::bridge::{Failure, TurnScope};

/// A change to the state, sent by the session or by finished work.
pub(super) type Job = Box<dyn FnOnce(&mut State) + Send>;
/// Work beside the actor that then changes the state.
pub(super) type Task = Pin<Box<dyn Future<Output = Job> + Send>>;
/// The agent's answer to a request.
pub(super) type Answer = oneshot::Receiver<Result<Value, RpcError>>;

/// The code `agy` ends with when it cannot write its session, among other reasons.
const WRITE_FAILED: i32 = 2;
/// With less than this left, the disk is why.
const DISK_FULL: u64 = 32 * 1024 * 1024;

const METHOD_NOT_FOUND: i64 = -32601;

pub(super) const SIGN_IN: &str = "The provider needs you to sign in. Sign in from its provider \
    settings or with its own CLI or app, then retry the turn.";

macro_rules! around {
    ($state:ident) => {
        Around {
            now: $state.shared.env.clock.now(),
            cwd: &$state.cwd,
            host: $state.shared.host.as_ref(),
            ids: $state.shared.env.ids.as_ref(),
            plans: &mut $state.plans,
            used_tokens: $state
                .provider_thread
                .context_usage
                .as_ref()
                .map(|usage| usage.used_tokens),
        }
    };
}

struct Outbox {
    tx: mpsc::Sender<ProviderResult<Update>>,
    queue: VecDeque<Update>,
    /// A task waits for room in the channel.
    waiting: bool,
}

/// How a Stop went.
pub(super) enum Stop {
    /// There was nothing to stop.
    Ended,
    Done,
    /// Told once the agent confirms.
    Waiting(oneshot::Receiver<()>),
}

/// Why a message cannot steer the turn.
pub(super) enum SteerRefusal {
    /// The turn ended or waits for an answer of the user. Nothing was sent, so the message can be
    /// the next turn.
    Declined,
    Failed(String),
}

pub(super) struct State {
    pub shared: Arc<Shared>,
    thread_id: ThreadId,
    session_id: ProviderSessionId,
    pub cwd: PathBuf,
    /// `None` once it exited or was stopped; the next turn starts another.
    agent: Option<Agent>,
    pub info: SessionInfo,
    pub provider_thread: OrchestrationV2ProviderThread,
    /// When it was last reported.
    published_at: vanish_contracts::DateTimeUtc,
    /// The rules of the last turn.
    pub policy: vanish_acp::RuntimePolicy,
    pub runtime: RuntimePolicy,
    own_mcp_tools: Option<OwnMcpTools>,
    read_roots: Vec<PathBuf>,
    /// The mode the session was put in.
    pub configured_mode: Option<String>,
    pub memory: Memory,
    turn: Option<Turn>,
    terminals: terminals::Terminals,
    had_turn: bool,
    /// Prompts of completed turns the agent has not answered.
    unanswered: HashMap<i64, Sent>,
    background: Background,
    /// The conversation was reopened, and no prompt was sent since.
    reopened: bool,
    late: Late,
    reads: Reads,
    plans: Plans,
    calls: HashMap<i64, oneshot::Sender<Result<Value, RpcError>>>,
    /// Stopped: what still arrives belongs to nothing.
    quarantined: bool,
    /// The agent goes with the turn that is being stopped, and its background work with it.
    stop_after_turn: bool,
    /// The last turn failed for a reason nobody told.
    failed_unexplained: bool,
    /// Processes that are being ended, and who waits for that.
    ending: u32,
    ended: Vec<oneshot::Sender<()>>,
    commands_waiters: Vec<oneshot::Sender<()>>,
    out: Outbox,
    spawned: Vec<Task>,
    finished: bool,
}

/// What a session begins with.
pub(super) struct Beginning {
    pub shared: Arc<Shared>,
    pub thread_id: ThreadId,
    pub session_id: ProviderSessionId,
    pub cwd: PathBuf,
    pub provider_thread: OrchestrationV2ProviderThread,
    pub runtime: RuntimePolicy,
    pub agent: Agent,
    pub info: SessionInfo,
    pub options: vanish_acp::SessionOptions,
    pub tx: mpsc::Sender<ProviderResult<Update>>,
}

impl State {
    pub(super) fn new(beginning: Beginning) -> Self {
        let Beginning { options, .. } = beginning;
        Self {
            shared: beginning.shared,
            thread_id: beginning.thread_id,
            session_id: beginning.session_id,
            cwd: beginning.cwd,
            agent: Some(beginning.agent),
            info: beginning.info,
            published_at: beginning.provider_thread.updated_at,
            provider_thread: beginning.provider_thread,
            policy: options.policy,
            runtime: beginning.runtime,
            own_mcp_tools: options.own_mcp_tools,
            read_roots: options.read_roots,
            configured_mode: None,
            memory: Memory::default(),
            turn: None,
            terminals: terminals::Terminals::default(),
            had_turn: false,
            unanswered: HashMap::new(),
            background: Background::default(),
            reopened: options.resume.is_some(),
            late: Late::default(),
            reads: Reads::default(),
            plans: Plans::new(),
            calls: HashMap::new(),
            quarantined: false,
            stop_after_turn: false,
            failed_unexplained: false,
            ending: 0,
            ended: Vec::new(),
            commands_waiters: Vec::new(),
            out: Outbox {
                tx: beginning.tx,
                queue: VecDeque::new(),
                waiting: false,
            },
            spawned: Vec::new(),
            finished: false,
        }
    }

    // The agent's process

    /// The next message; never without an agent.
    pub(super) async fn next(&mut self) -> Incoming {
        match &mut self.agent {
            Some(agent) => agent.receive().await,
            None => std::future::pending().await,
        }
    }

    pub(super) fn has_agent(&self) -> bool {
        self.agent.is_some()
    }

    pub(super) fn processes(&self) -> Option<Vec<u32>> {
        self.agent
            .as_ref()
            .map_or_else(|| Some(Vec::new()), Agent::processes)
    }

    /// Has the agent ask before each change, unless the turn lets it decide.
    pub(super) fn hold_back(&self) -> Result<(), vanish_acp::Error> {
        match &self.agent {
            Some(agent) => agent.ask_first(!settings::decides_itself(&self.info, &self.policy)),
            None => Ok(()),
        }
    }

    /// Ends the program. The next one must not open the conversation before it is gone.
    fn stop_agent(&mut self) {
        let Some(agent) = self.agent.take() else {
            return;
        };
        self.calls.clear();
        self.end_background(OrchestrationV2TurnItemStatus::Failed);
        self.ending += 1;
        self.spawn(async move {
            agent.stop().await;
            Box::new(State::agent_ended) as Job
        });
    }

    /// What outlived its turn ends with the agent.
    fn end_background(&mut self, status: OrchestrationV2TurnItemStatus) {
        self.terminals.clear();
        self.unanswered.clear();
        let awaited = !self.background.tasks().is_empty();
        let now = self.shared.env.clock.now();
        for update in self.background.end(status, &self.cwd, now) {
            self.emit(update);
        }
        if awaited && self.turn.is_none() {
            self.publish_thread();
        }
    }

    fn agent_ended(&mut self) {
        self.ending = self.ending.saturating_sub(1);
        if self.ending == 0 {
            for waiter in std::mem::take(&mut self.ended) {
                // Whoever waited may be gone.
                let _ = waiter.send(());
            }
        }
    }

    /// Ends the program for another to take its place, and tells when it is gone.
    pub(super) fn replace_agent(&mut self) -> Option<oneshot::Receiver<()>> {
        self.stop_agent();
        (self.ending > 0).then(|| {
            let (tx, rx) = oneshot::channel();
            self.ended.push(tx);
            rx
        })
    }

    pub(super) fn connected(
        &mut self,
        agent: Agent,
        info: SessionInfo,
        options: vanish_acp::SessionOptions,
    ) {
        self.agent = Some(agent);
        self.info = info;
        self.reopened = options.resume.is_some();
        self.policy = options.policy;
        self.own_mcp_tools = options.own_mcp_tools;
        // A failed prompt may have been dropped, so the agent is told everything again.
        self.memory = Memory::default();
        self.configured_mode = None;
        self.drop_late();
    }

    fn agent_closed(&mut self, reason: Option<String>) {
        let Some(agent) = self.agent.take() else {
            return;
        };
        self.calls.clear();
        self.end_background(OrchestrationV2TurnItemStatus::Failed);
        self.ending += 1;
        let home = self.shared.config.launch.env.get(OsStr::new("GEMINI_HOME"));
        let home = home.map(PathBuf::from);
        self.spawn(async move {
            let code = agent.stop().await;
            let full = match home.filter(|_| code == Some(WRITE_FAILED)) {
                Some(home) => is_disk_full(home).await,
                None => false,
            };
            Box::new(move |state: &mut State| {
                state.agent_exited(code, full, reason.as_deref());
                state.agent_ended();
            }) as Job
        });
    }

    fn agent_exited(&mut self, code: Option<i32>, disk_full: bool, reason: Option<&str>) {
        tracing::warn!(?code, reason, "the ACP agent has ended");
        self.late.requests.clear();
        let Some(turn) = &mut self.turn else { return };
        // The turn had everything it waited for.
        if !turn.needs_agent() {
            self.finish(End::of(TerminalStatus::Completed));
            return;
        }
        if turn.interrupted {
            self.finish(End::of(TerminalStatus::Interrupted));
            return;
        }
        turn.fail_calls(false, &mut around!(self));
        if disk_full {
            self.finish(End::cut(failure::storage_full()));
            return;
        }
        let exit = code.map_or_else(String::new, |code| format!(" with code {code}"));
        let message = format!(
            "The provider process exited{exit}. Check the server logs for the provider's output, \
             then retry the turn."
        );
        let settled = turn.is_settled();
        let known = !settled && reason.is_none();
        self.finish(End::failed(&Failure {
            class: Some(if settled {
                OrchestrationV2ProviderFailureClass::TransportError
            } else {
                OrchestrationV2ProviderFailureClass::ProviderError
            }),
            message: known.then_some(message.as_str()),
            code: known.then_some("process_exited"),
            ..Failure::default()
        }));
    }

    /// Sends a request; the answer comes to the receiver, which fails when the agent ends.
    pub(super) fn call(&mut self, method: &str, params: Value) -> Result<Answer, String> {
        let agent = self.agent.as_mut().ok_or(GONE)?;
        let id = agent
            .request(method, params)
            .map_err(|error| error.to_string())?;
        let (tx, rx) = oneshot::channel();
        self.calls.insert(id, tx);
        Ok(rx)
    }

    fn respond(&self, rpc: &Value, answer: Value) {
        if let Some(agent) = &self.agent
            && let Err(error) = agent.respond(rpc, answer)
        {
            // The end of the agent is reported by its closed output.
            tracing::warn!(%error, "could not answer the ACP agent");
        }
    }

    fn cancel_prompt(&self, user_stop: bool) -> bool {
        let mut params = json!({"sessionId": self.info.session_id});
        if user_stop && self.shared.cli() == Some(vanish_acp::Cli::Grok) {
            // Grok only suppresses late task wakes for a stop gesture.
            params["_meta"] = json!({"cancelTrigger": "ctrl_c"});
        }
        self.agent
            .as_ref()
            .is_some_and(|agent| agent.notify("session/cancel", params).is_ok())
    }

    pub(super) fn receive(&mut self, incoming: Incoming) {
        match incoming {
            Incoming::Notification { method, params } => {
                if method == "session/update"
                    || (self.shared.cli() == Some(vanish_acp::Cli::Grok)
                        && matches!(
                            method.as_str(),
                            "x.ai/session_notification"
                                | "_x.ai/session_notification"
                                | "_x.ai/session/update"
                        )
                        && matches!(
                            params["update"]["sessionUpdate"].as_str(),
                            Some("subagent_spawned" | "subagent_progress" | "subagent_finished")
                        ))
                {
                    self.session_update(params);
                } else if self.shared.cli() == Some(vanish_acp::Cli::Grok)
                    && let Some((id, response)) = self
                        .turn
                        .as_ref()
                        .and_then(|turn| turn.grok_completion(&method, &params))
                {
                    self.response(id, Ok(response));
                }
            }
            Incoming::Request { id, method, params } => self.agent_request(id, method, params),
            Incoming::Response { id, result } => self.response(id, result),
            Incoming::Closed(reason) => self.agent_closed(reason),
        }
    }

    fn response(&mut self, id: i64, result: Result<Value, RpcError>) {
        if let Some(waiting) = self.calls.remove(&id) {
            // Whoever asked may be gone.
            let _ = waiting.send(result);
            return;
        }
        if let Some(sent) = self.unanswered.remove(&id) {
            let reason = result.as_ref().map(|answer| answer["stopReason"].as_str());
            if matches!(reason, Ok(reason) if !matches!(reason, Some("cancelled" | "refusal"))) {
                self.memory.delivered(sent.delivery);
            }
            return;
        }
        let Some(turn) = &mut self.turn else { return };
        let end = match result {
            Ok(response) => {
                let (delivered, end) = turn.answered(id, &response, &mut around!(self));
                if let Some(delivered) = delivered {
                    self.memory.delivered(delivered);
                }
                end
            }
            Err(_) if !turn.refused(id) => None,
            Err(_) if turn.interrupted => Some(End::of(TerminalStatus::Interrupted)),
            Err(error) => {
                tracing::warn!(code = error.code, "ACP prompt failed");
                let now = self.shared.env.clock.now();
                let cli = self.shared.cli();
                let login = error.needs_login();
                if cli.is_some() && login {
                    self.shared.host.login_required();
                }
                let known = if cli.is_none() && !login {
                    failure::of_error(&error.message, turn.has_worked(), now)
                } else {
                    None
                };
                turn.fail_calls(true, &mut around!(self));
                Some(known.map_or_else(
                    || {
                        End::failed(&Failure {
                            class: Some(OrchestrationV2ProviderFailureClass::ProviderError),
                            // The agent's own text may hold anything; only what is known is shown.
                            message: login.then(|| cli.map_or(SIGN_IN, vanish_acp::Cli::sign_in)),
                            ..Failure::default()
                        })
                    },
                    End::cut,
                ))
            }
        };
        if let Some(end) = end {
            self.finish(end);
        }
    }

    // Updates of the agent

    fn session_update(&mut self, mut params: Value) {
        if params["_meta"]["isReplay"] == true {
            return;
        }
        if let Some(cli) = self.shared.cli() {
            if !params["update"].is_object() {
                return;
            }
            cli.normalize(&mut params["update"]);
            if cli == vanish_acp::Cli::Devin {
                let owner =
                    params["update"]["_meta"]["cognition.ai/subagent_context"]["parentAgentId"]
                        .as_str()
                        .filter(|id| *id != "root")
                        .or_else(|| params["sessionId"].as_str());
                if let Some(id) = owner
                    && id != self.info.session_id
                {
                    if let Some(turn) = &mut self.turn {
                        turn.devin_child_chunk(id, &params["update"]);
                    }
                    return;
                }
            }
        }
        if params["sessionId"] != self.info.session_id.as_str() {
            return;
        }
        if self.shared.cli() == Some(vanish_acp::Cli::Devin) {
            self.terminals.embed(&mut params["update"]);
        }
        self.reads.repair(&mut params["update"]);
        self.update(&params["update"]);
    }

    fn update(&mut self, update: &Value) {
        self.info.apply(update);
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        if matches!(kind, "available_commands_update" | "config_option_update") {
            self.shared.host.session_changed(&self.cwd, &self.info);
        }
        if kind == "available_commands_update" {
            for waiter in std::mem::take(&mut self.commands_waiters) {
                let _ = waiter.send(());
            }
        }
        if self.earlier_command(update) {
            return;
        }
        match &mut self.turn {
            Some(turn) => turn.update(update, &mut around!(self)),
            None if self.quarantined => {}
            None => {
                if self.late.keep(&self.info.session_id, update) {
                    self.request_continuation();
                }
            }
        }
        match kind {
            "usage_update" => {
                if let Some(usage) = usage::context_usage(update) {
                    self.provider_thread.context_usage = Some(usage);
                    self.publish_thread();
                }
            }
            "session_info_update" => {
                usage::merge_metadata(&mut self.provider_thread.native_metadata, update);
                self.publish_thread();
            }
            _ => self.take_compaction(),
        }
    }

    /// Shows the progress and the end of a command of an earlier turn. The agent goes on after
    /// the end.
    fn earlier_command(&mut self, update: &Value) -> bool {
        let now = self.shared.env.clock.now();
        let Some((rows, ended)) = self.background.update(update, &self.cwd, now) else {
            return false;
        };
        for row in rows.into_iter().flatten() {
            self.emit(row);
        }
        if ended && self.turn.is_some() {
            self.background.forget_ended();
        } else if ended {
            self.request_continuation();
        }
        true
    }

    /// The agent replaced its history: it forgot what it was told, and the context is empty.
    fn take_compaction(&mut self) {
        if let Some(turn) = &mut self.turn
            && std::mem::take(&mut turn.compacted)
        {
            self.memory.compacted();
            self.provider_thread.context_usage = None;
        }
    }

    /// Reports the provider thread as it is now, also between turns.
    fn publish_thread(&mut self) {
        let now = self.shared.env.clock.now();
        let thread = &mut self.provider_thread;
        let idle = self.turn.is_none();
        thread.pending_background_tasks = self.background.tasks();
        thread.updated_at = now;
        if idle {
            if thread.status == OrchestrationV2ProviderThreadStatus::Active {
                thread.status = OrchestrationV2ProviderThreadStatus::Idle;
            }
            // A report in the same millisecond as the end of the turn must win over it.
            thread.updated_at = now.max(
                vanish_contracts::DateTimeUtc::from_epoch_millis(
                    self.published_at.epoch_millis() + 1,
                )
                .unwrap_or(now),
            );
        }
        self.published_at = thread.updated_at;
        let update = self.thread_update(idle);
        self.emit(update);
    }

    fn thread_update(&self, session_scoped: bool) -> Update {
        Update::ProviderThreadUpdated {
            driver: self.shared.agency.driver.clone(),
            provider_thread: Box::new(self.provider_thread.clone()),
            pending_background_work: None,
            session_scoped: session_scoped.then_some(true),
            retained_native_turn_ids: None,
        }
    }

    /// Asks the core for a run that shows what came by itself.
    fn request_continuation(&mut self) {
        if self.late.requested || !self.had_turn {
            return;
        }
        self.late.requested = true;
        self.emit(Update::ContinuationRequested {
            driver: self.shared.agency.driver.clone(),
            request: Box::new(ContinuationRequest {
                thread_id: self.thread_id.clone(),
                provider_thread_id: self.provider_thread.id.clone(),
                detail: None,
                notification: None,
            }),
        });
    }

    /// Nobody will show what came by itself.
    pub(super) fn drop_late(&mut self) {
        for request in std::mem::take(&mut self.late).requests {
            self.respond(&request.rpc, dropped(&request.method));
        }
        let awaited = self.background.tasks().len();
        self.background.forget_ended();
        if self.turn.is_none() && self.background.tasks().len() < awaited {
            self.publish_thread();
        }
    }

    // Requests of the agent

    fn agent_request(&mut self, rpc: Value, method: String, params: Value) {
        let ours = params["sessionId"] == self.info.session_id.as_str();
        match method.as_str() {
            "x.ai/ask_user_question" | "_x.ai/ask_user_question"
                if self.shared.cli() == Some(vanish_acp::Cli::Grok) =>
            {
                self.grok_questions(rpc, &method, &params)
            }
            "session/request_permission" if ours => self.permission(rpc, method, params),
            "session/request_permission" => self.respond(&rpc, cancelled()),
            "elicitation/create" | "session/elicitation" => self.form(rpc, method, params),
            "fs/read_text_file" if ours => self.read_file(rpc, params),
            m if ours
                && m.starts_with("terminal/")
                && self.shared.cli() == Some(vanish_acp::Cli::Devin) =>
            {
                self.terminal(rpc, m, params)
            }
            _ => {
                if let Some(agent) = &self.agent {
                    // The end of the agent is reported by its closed output.
                    let _ = agent.respond_error(&rpc, METHOD_NOT_FOUND, "Method not found");
                }
            }
        }
    }

    fn read_file(&mut self, rpc: Value, params: Value) {
        let path = params["path"].as_str().unwrap_or_default().to_owned();
        let cwd = self.cwd.clone();
        let mut roots = self.policy.extra_roots.clone();
        roots.extend(self.read_roots.iter().cloned());
        self.spawn(async move {
            let result = read_text_file(params, cwd, roots).await;
            Box::new(move |state: &mut State| {
                state.read_answered(&path, result.is_ok());
                match result {
                    Ok(content) => state.respond(&rpc, content),
                    Err((code, message)) => {
                        if let Some(agent) = &state.agent {
                            // As above.
                            let _ = agent.respond_error(&rpc, code, &message);
                        }
                    }
                }
            }) as Job
        });
    }

    fn read_answered(&mut self, path: &str, served: bool) {
        if let Some(id) = self.reads.answered(path, served)
            && !is_forwarded_child_call(&id, &self.info.session_id)
        {
            self.update(&json!({
                "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed",
            }));
        }
    }

    /// Keeps a request until a run can show it. False when nobody will.
    fn waits_for_turn(&mut self, rpc: &Value, method: &str, params: &Value) -> bool {
        if self.turn.is_some() {
            return false;
        }
        if self.quarantined || !self.had_turn || self.late.requests.len() >= MAX_REQUESTS {
            self.respond(rpc, dropped(method));
            return true;
        }
        self.late.requests.push(late::Request {
            rpc: rpc.clone(),
            method: method.to_owned(),
            params: params.clone(),
        });
        self.request_continuation();
        true
    }

    fn permission(&mut self, rpc: Value, method: String, mut params: Value) {
        if let Some(cli) = self.shared.cli() {
            cli.permission_options(&mut params);
        }
        if self.turn.as_ref().is_some_and(|turn| turn.interrupted) {
            self.respond(&rpc, cancelled());
            return;
        }
        let call = &params["toolCall"];
        let id = call["toolCallId"].as_str().unwrap_or_default().to_owned();
        let question = question(&params);
        // What the call was announced with fills in what the request leaves out.
        let mut known = self
            .turn
            .as_ref()
            .and_then(|turn| turn.known_call(&id))
            .cloned()
            .unwrap_or_default();
        known.apply(call);
        let kind = if params["subject"]["type"] == "command" {
            "execute".to_owned()
        } else {
            known.kind().unwrap_or("unknown").to_owned()
        };
        if question.is_none() {
            let disposition = if is_housekeeping(&self.policy, &kind, &known.changed, call) {
                Disposition::Allow
            } else {
                permission_disposition(
                    &self.policy,
                    self.policy.disposition(Some(&kind), &known.changed),
                    &known.merged(),
                    self.own_mcp_tools.as_ref(),
                )
            };
            if disposition == Disposition::Allow {
                self.respond(&rpc, selected(&params, &["allow_once", "allow_always"]));
                return;
            }
        }
        if self.waits_for_turn(&rpc, &method, &params) {
            return;
        }
        let prompt = params["subject"]["command"]
            .as_str()
            .filter(|command| !command.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| swarm::title(&known))
            .or_else(|| known.approval_prompt(&kind));
        let native_session = self.info.session_id.clone();
        self.ask(rpc.clone(), &method, move |turn, ids, session_id, now| {
            let question_id = format!("{native_session}:question:{id}");
            let key = match &question {
                Some(_) => question_id.clone(),
                None => format!("{}:approval:{id}", turn.native_id()),
            };
            let ordinal = turn.asked(Some(&id), &key, now);
            let place = Place {
                records: &turn.records,
                session_id,
                native_id: if question.is_some() {
                    &question_id
                } else {
                    &id
                },
                native_request_id: &id,
                ordinal,
                ids,
                now,
            };
            match question {
                Some(question) => place.questions(rpc, Asked::Choice { params, question }),
                None => place.approval(rpc, params, &kind, prompt),
            }
        });
    }

    fn grok_questions(&mut self, rpc: Value, method: &str, params: &Value) {
        let params = if matches!(
            params["method"].as_str(),
            Some("x.ai/ask_user_question" | "_x.ai/ask_user_question")
        ) {
            &params["params"]
        } else {
            params
        };
        let request = params["toolCallId"]
            .as_str()
            .filter(|id| !id.trim().is_empty());
        let Some((id, questions)) = request
            .zip(vanish_acp::GrokQuestions::parse(params))
            .filter(|_| {
                params["sessionId"] == self.info.session_id.as_str()
                    && self.turn.as_ref().is_some_and(|turn| !turn.interrupted)
            })
        else {
            self.respond(&rpc, vanish_acp::GrokQuestions::cancelled());
            return;
        };
        self.ask(rpc.clone(), method, move |turn, ids, session_id, now| {
            let key = format!("{}:question:{id}", turn.native_id());
            let ordinal = turn.asked(Some(id), &key, now);
            Place {
                records: &turn.records,
                session_id,
                native_id: &key,
                native_request_id: id,
                ordinal,
                ids,
                now,
            }
            .questions(rpc, Asked::Grok(Box::new(questions)))
        });
    }

    fn form(&mut self, rpc: Value, method: String, params: Value) {
        let form = (params["mode"] == "form")
            .then(|| {
                Form::parse_antigravity(
                    &params["requestedSchema"],
                    params["message"].as_str().unwrap_or_default(),
                )
            })
            .flatten();
        let Some(form) = form else {
            self.respond(&rpc, json!({"action": "decline"}));
            return;
        };
        if self.turn.as_ref().is_some_and(|turn| turn.interrupted) {
            self.respond(&rpc, dropped(&method));
            return;
        }
        if self.waits_for_turn(&rpc, &method, &params) {
            return;
        }
        self.ask(rpc.clone(), &method, move |turn, ids, session_id, now| {
            let native_id = turn.next_elicitation();
            let ordinal = turn.asked(None, &native_id, now);
            Place {
                records: &turn.records,
                session_id,
                native_id: &native_id,
                native_request_id: &native_id,
                ordinal,
                ids,
                now,
            }
            .questions(rpc, Asked::Form(Box::new(form)))
        });
    }

    /// Shows what the agent asks in the turn.
    fn ask(
        &mut self,
        rpc: Value,
        method: &str,
        show: impl FnOnce(
            &mut Turn,
            &dyn crate::model::IdSource,
            &ProviderSessionId,
            vanish_contracts::DateTimeUtc,
        ) -> Option<super::requests::Shown>,
    ) {
        let now = self.shared.env.clock.now();
        let shown = self.turn.as_mut().and_then(|turn| {
            let ids = self.shared.env.ids.as_ref();
            let (id, pending, updates) = show(turn, ids, &self.session_id, now)?;
            turn.pending.insert(id, pending);
            turn.out.extend(updates);
            Some(())
        });
        if shown.is_none() {
            self.respond(&rpc, dropped(method));
        }
    }

    pub(super) fn answer(&mut self, answer: &RequestAnswer) -> Result<(), String> {
        let pending = self
            .turn
            .as_mut()
            .and_then(|turn| turn.pending.get_mut(&answer.request_id))
            .ok_or_else(|| {
                format!(
                    "No pending ACP runtime request {}",
                    answer.request_id.as_str()
                )
            })?;
        let response = pending.answer(answer).map_err(|error| error.to_string())?;
        let rpc = pending.rpc.clone();
        if let Some(command) = pending.terminal.take() {
            let run = response["outcome"]["optionId"] == "run";
            self.run_terminal(&rpc, run.then_some(*command));
        } else {
            self.agent
                .as_ref()
                .ok_or(GONE)?
                .respond(&rpc, response)
                .map_err(|error| error.to_string())?;
        }
        if let Some(turn) = &mut self.turn {
            turn.pending.shift_remove(&answer.request_id);
            turn.resumed();
        }
        Ok(())
    }

    // Turns

    /// The active turn, which must end before another starts.
    pub(super) fn active_turn(&self) -> Option<ProviderTurnId> {
        self.turn
            .as_ref()
            .map(|turn| turn.records.scope.provider_turn_id.clone())
    }

    fn new_turn(&self, input: TurnInput) -> Turn {
        let instance = self.shared.config.instance_id.clone();
        Turn::new(
            input,
            &|scope: TurnScope| Records {
                scope,
                instance: instance.clone(),
            },
            &self.shared.agency.driver,
            &self.info.session_id,
            self.shared.env.clock.now(),
        )
    }

    /// Sends the prompt of a new turn.
    pub(super) fn begin(&mut self, input: TurnInput, message: Message) -> Result<(), String> {
        if let Some(active) = self.active_turn() {
            return Err(still_active(&active));
        }
        // A session/update can arrive while the attachments are being read.
        if let Some(cli) = self.shared.cli() {
            settings::check_cli_mode(cli, &self.info, &self.policy, self.runtime.interaction_mode)?;
            settings::check_cli_selection(&self.info, &input.model_selection)?;
        }
        // The program goes on by itself with work that was cut short, before it has our tools.
        if std::mem::take(&mut self.reopened) && input.restart_continuation_of_run_id.is_some() {
            self.cancel_prompt(false);
        }
        let (blocks, delivery) = self.memory.prompt(message);
        let mut params = json!({"sessionId": self.info.session_id, "prompt": blocks});
        if self.shared.cli() == Some(vanish_acp::Cli::Grok) {
            let id = input.attempt_id.as_str();
            params["_meta"] = json!({"promptId":id, "requestId":id});
        }
        let rpc = self
            .agent
            .as_mut()
            .ok_or(GONE)?
            .request("session/prompt", params)
            .map_err(|error| error.to_string())?;
        self.reads.reset();
        let mut turn = self.new_turn(input);
        turn.prompted(rpc, delivery, None);
        self.open_turn(turn);
        // What the agent asked before shows in this run.
        for request in std::mem::take(&mut self.late.requests) {
            self.agent_request(request.rpc, request.method, request.params);
        }
        Ok(())
    }

    /// Shows what came by itself as a turn of its own.
    pub(super) fn continue_turn(&mut self, input: TurnInput) -> Result<(), String> {
        if let Some(active) = self.active_turn() {
            return Err(still_active(&active));
        }
        let turn = self.new_turn(input);
        self.open_turn(turn);
        let late = std::mem::take(&mut self.late);
        let nothing = late.updates.is_empty() && late.requests.is_empty();
        for update in &late.updates {
            if let Some(turn) = &mut self.turn {
                turn.update(update, &mut around!(self));
            }
            self.take_compaction();
        }
        for request in late.requests {
            self.agent_request(request.rpc, request.method, request.params);
        }
        if nothing && (!late.requested || self.agent.is_none()) {
            self.finish(End::of(TerminalStatus::Completed));
        } else if let Some(turn) = &mut self.turn {
            turn.continues(nothing);
        }
        Ok(())
    }

    fn open_turn(&mut self, turn: Turn) {
        self.quarantined = false;
        self.stop_after_turn = false;
        self.had_turn = true;
        let now = self.shared.env.clock.now();
        let known = std::mem::replace(
            &mut self.provider_thread,
            (*turn.input.provider_thread).clone(),
        );
        let thread = &mut self.provider_thread;
        if known.context_usage.is_some() {
            thread.context_usage = known.context_usage;
        }
        if known.native_metadata.is_some() {
            thread.native_metadata = known.native_metadata;
        }
        thread.provider_session_id = Some(self.session_id.clone());
        thread.status = OrchestrationV2ProviderThreadStatus::Active;
        self.background.forget_ended();
        thread.pending_background_tasks = self.background.tasks();
        thread.goal = None;
        thread.updated_at = now;
        self.published_at = now;
        let record = turn.record(None);
        self.turn = Some(turn);
        if let Some(record) = record {
            self.emit_turn(record);
        }
        let update = self.thread_update(false);
        self.emit(update);
    }

    fn emit_turn(&mut self, record: vanish_contracts::OrchestrationV2ProviderTurn) {
        self.emit(Update::ProviderTurnUpdated {
            driver: self.shared.agency.driver.clone(),
            thread_id: Some(self.thread_id.clone()),
            provider_turn: Box::new(record),
            retained_runtime_request_ids: None,
        });
    }

    /// Sends a message into the running turn.
    pub(super) fn steer(
        &mut self,
        input: &SteerInput,
        message: Message,
    ) -> Result<(), SteerRefusal> {
        if self.shared.cli().is_some() {
            return Err(SteerRefusal::Declined);
        }
        let now = self.shared.env.clock.now();
        let turn = self
            .turn
            .as_mut()
            .filter(|turn| turn.records.scope.provider_turn_id == input.provider_turn_id)
            // The server may still be recording that the turn ended.
            .ok_or(SteerRefusal::Declined)?;
        if turn.interrupted {
            return Err(SteerRefusal::Failed(format!(
                "Provider turn {} is being stopped and cannot be steered.",
                input.provider_turn_id.as_str()
            )));
        }
        if turn.is_waiting() {
            return Err(SteerRefusal::Declined);
        }
        let agent = self.agent.as_mut().ok_or(SteerRefusal::Declined)?;
        let (blocks, delivery) = self.memory.prompt(message);
        let params = json!({"sessionId": self.info.session_id, "prompt": blocks});
        let rpc = agent
            .request("session/prompt", params)
            .map_err(|error| SteerRefusal::Failed(error.to_string()))?;
        self.reads.reset();
        let message_id = &input.message.message_id;
        let waits = turn.steered(message_id, now);
        turn.prompted(rpc, delivery, Some(message_id.clone()));
        if waits {
            turn.steer_status(message_id.clone(), SteerStatus::Pending, false);
        }
        Ok(())
    }

    /// Stops the turn, and with `restart` also everything the agent still does.
    pub(super) fn interrupt(&mut self, turn_id: &ProviderTurnId, restart: bool) -> Stop {
        if self.active_turn().as_ref() != Some(turn_id) {
            let background = !self.late.is_empty() || self.background.is_running();
            if restart && self.turn.is_none() && background {
                self.end_background(OrchestrationV2TurnItemStatus::Interrupted);
                self.drop_late();
                self.quarantined = true;
                self.stop_agent();
            }
            return Stop::Ended;
        }
        if restart {
            self.end_background(OrchestrationV2TurnItemStatus::Interrupted);
            self.drop_late();
            self.quarantined = true;
            self.stop_after_turn = true;
        }
        let now = self.shared.env.clock.now();
        let Some(turn) = &mut self.turn else {
            return Stop::Ended;
        };
        self.terminals.clear();
        turn.stop();
        let settled = turn.is_settled();
        for (rpc, answer) in turn.withdraw(now) {
            self.respond(&rpc, answer);
        }
        let needs_stop = !settled || restart || self.shared.cli() == Some(vanish_acp::Cli::Grok);
        let cancelled = needs_stop && self.cancel_prompt(true);
        if settled || !cancelled {
            self.finish(End::of(TerminalStatus::Interrupted));
            return Stop::Done;
        }
        let (tx, rx) = oneshot::channel();
        if let Some(turn) = &mut self.turn {
            turn.waiters.push(tx);
        }
        Stop::Waiting(rx)
    }

    pub(super) fn await_background(&mut self, awaited: bool) -> bool {
        self.turn
            .as_mut()
            .is_some_and(|turn| turn.await_background(awaited))
    }

    /// The agent may still go on by itself.
    pub(super) fn has_background_work(&self) -> bool {
        !self.late.is_empty() || !self.unanswered.is_empty() || self.background.is_awaited()
    }

    /// A command of an earlier turn still runs.
    pub(super) fn has_detached_command(&self) -> bool {
        self.background.is_running()
    }

    fn finish(&mut self, end: End) {
        self.terminals.clear();
        let Some(turn) = &mut self.turn else { return };
        let mut end = if turn.interrupted {
            End::of(TerminalStatus::Interrupted)
        } else {
            end
        };
        if end.aftermath == Aftermath::Unknown {
            // Something in the history may fail every prompt, which only a second try can tell.
            if std::mem::replace(&mut self.failed_unexplained, true) {
                end = End::cut(failure::repeated());
            }
        } else {
            self.failed_unexplained = false;
        }
        let broken = end.aftermath == Aftermath::Broken;
        self.stop_after_turn |= broken;
        let status = end.status;
        let now = self.shared.env.clock.now();
        for (rpc, answer) in turn.withdraw(now) {
            self.respond(&rpc, answer);
        }
        let Some(turn) = &mut self.turn else { return };
        turn.wind_up(&end, &mut around!(self));
        self.take_compaction();
        self.report_selection();
        self.take_turn_updates();
        let Some(mut turn) = self.turn.take() else {
            return;
        };
        if status == TerminalStatus::Completed {
            self.background.add(turn.detach(now));
            self.unanswered.extend(turn.take_prompts());
            if self.agent.is_none() {
                self.end_background(OrchestrationV2TurnItemStatus::Failed);
            }
        }
        if let Some(record) = turn.record(Some((status, now))) {
            self.emit_turn(record);
        }
        let ordinal = turn.input.run_ordinal;
        let thread = &mut self.provider_thread;
        thread.pending_background_tasks = self.background.tasks();
        thread.last_run_ordinal = Some(ordinal);
        thread.first_run_ordinal.get_or_insert(ordinal);
        if broken {
            thread.status = OrchestrationV2ProviderThreadStatus::Error;
        }
        thread.updated_at = now;
        self.published_at = now;
        let update = self.thread_update(false);
        self.emit(update);
        let terminal = turn.terminal(end, now);
        self.emit(Update::TurnTerminal(Box::new(terminal)));
        for waiter in turn.waiters {
            // Whoever stopped the turn may have given up.
            let _ = waiter.send(());
        }
        if std::mem::take(&mut self.stop_after_turn) {
            self.stop_agent();
        }
    }

    /// The agent may have changed its model or mode itself.
    fn report_selection(&mut self) {
        let Some(turn) = &self.turn else { return };
        let selection: &ModelSelection = &turn.input.model_selection;
        let model_change = settings::model_change(&self.info, selection);
        let changes: Vec<_> =
            settings::mode_change(&self.info, selection, self.configured_mode.as_deref())
                .into_iter()
                .collect();
        if model_change.is_none() && changes.is_empty() {
            return;
        }
        let update = Update::ThreadModelSelectionUpdated {
            driver: self.shared.agency.driver.clone(),
            thread_id: self.thread_id.clone(),
            instance_id: selection.instance_id.clone(),
            model_change,
            changes,
        };
        self.configured_mode = self.info.current_mode().1.map(str::to_owned);
        self.emit(update);
    }

    /// Tells when the agent named its commands; `None` when it did.
    pub(super) fn commands_known(&mut self) -> Option<oneshot::Receiver<()>> {
        self.info.commands.is_null().then(|| {
            let (tx, rx) = oneshot::channel();
            self.commands_waiters.push(tx);
            rx
        })
    }

    /// A new conversation takes the place of the old one.
    pub(super) fn rewound(&mut self) -> OrchestrationV2ProviderThread {
        let driver = &self.shared.agency.driver;
        let thread = &mut self.provider_thread;
        thread.native_thread_ref = Some(crate::sessions::bridge::strong_ref(
            driver,
            &self.info.session_id,
        ));
        thread.native_conversation_head_ref = None;
        thread.native_metadata = read(json!({"itemIdentityVersion": 2}));
        thread.status = OrchestrationV2ProviderThreadStatus::Idle;
        thread.updated_at = self.shared.env.clock.now();
        self.plans.clear();
        thread.clone()
    }

    // The update stream

    fn emit(&mut self, update: Update) {
        self.take_turn_updates();
        self.out.queue.push_back(update);
    }

    fn take_turn_updates(&mut self) {
        if let Some(turn) = &mut self.turn {
            self.out.queue.extend(turn.out.drain(..));
        }
    }

    pub(super) fn backlog(&self) -> usize {
        self.out.queue.len()
    }

    /// Hands queued updates to the channel, as far as it takes them.
    pub(super) fn flush(&mut self) {
        self.take_turn_updates();
        if self.out.waiting {
            return;
        }
        while let Some(update) = self.out.queue.pop_front() {
            match self.out.tx.try_send(Ok(update)) {
                Ok(()) => {}
                Err(TrySendError::Full(update)) => {
                    let Ok(update) = update else { continue };
                    self.out.queue.push_front(update);
                    self.out.waiting = true;
                    let tx = self.out.tx.clone();
                    self.spawn(async move {
                        let permit = tx.reserve_owned().await.ok();
                        Box::new(move |state: &mut State| state.resume(permit)) as Job
                    });
                    break;
                }
                Err(TrySendError::Closed(_)) => self.out.queue.clear(),
            }
        }
    }

    fn resume(&mut self, permit: Option<mpsc::OwnedPermit<ProviderResult<Update>>>) {
        self.out.waiting = false;
        match permit {
            Some(permit) => {
                if let Some(update) = self.out.queue.pop_front() {
                    permit.send(Ok(update));
                }
            }
            None => self.out.queue.clear(),
        }
    }

    // Work and timers

    fn spawn<F>(&mut self, work: F)
    where
        F: Future<Output = Job> + Send + 'static,
    {
        self.spawned.push(Box::pin(work));
    }

    pub(super) fn take_spawned(&mut self) -> Vec<Task> {
        std::mem::take(&mut self.spawned)
    }

    /// The next time something is to be done by itself; `None` without a turn or a command the
    /// thread waits for.
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        let background = self.background.is_running();
        let turn = self.turn.as_ref();
        let turn = turn.and_then(|turn| turn.deadline(background));
        [turn, self.background.due()].into_iter().flatten().min()
    }

    pub(super) fn on_timer(&mut self, at: Instant) {
        let now = self.shared.env.clock.now();
        if self.background.give_up(at) && self.turn.is_none() {
            self.publish_thread();
        }
        let background = self.background.is_running();
        let Some(turn) = &mut self.turn else { return };
        match turn.on_timer(at, now, background) {
            None => {}
            Some(Expired::Settled(status)) => self.finish(End::of(status)),
            Some(Expired::Silent) => {
                turn.fail_calls(false, &mut around!(self));
                let message = format!(
                    "{} sent nothing for 15 minutes, so Vanish stopped the turn and restarted \
                     the agent. Send a message to continue.",
                    self.shared.agency.name
                );
                self.stop_after_turn = true;
                self.finish(End::failed(&Failure {
                    class: Some(OrchestrationV2ProviderFailureClass::ProviderError),
                    message: Some(&message),
                    ..Failure::default()
                }));
            }
        }
    }

    /// Ends the session. What it still did is not reported.
    pub(super) fn close(&mut self) {
        self.finished = true;
    }

    pub(super) fn finished(&self) -> bool {
        self.finished
    }

    /// The agent, to be stopped when the session is over.
    pub(super) fn take_agent(&mut self) -> Option<Agent> {
        self.agent.take()
    }
}

async fn is_disk_full(folder: PathBuf) -> bool {
    let left = tokio::task::spawn_blocking(move || fs4::available_space(folder));
    matches!(left.await, Ok(Ok(left)) if left < DISK_FULL)
}

const GONE: &str = "The agent's process has ended.";

fn still_active(turn: &ProviderTurnId) -> String {
    format!("ACP provider turn {} is still active", turn.as_str())
}

/// The answer to a request of `method` that nobody can see.
fn dropped(method: &str) -> Value {
    match method {
        "session/request_permission" => cancelled(),
        "x.ai/ask_user_question" | "_x.ai/ask_user_question" => {
            vanish_acp::GrokQuestions::cancelled()
        }
        _ => json!({"action": "cancel"}),
    }
}
