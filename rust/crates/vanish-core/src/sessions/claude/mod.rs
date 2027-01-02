//! The Claude bridge: `vanish-claude` behind [`crate::model::ProviderAdapter`]. Records are built
//! with [`super::bridge`].
//!
//! The program is the installed `claude`, driven through the official SDK with the account's own
//! files. The bridge reads nothing of an account and changes nothing the program says about
//! itself.

mod background;
mod goal;
mod launch;
mod message;
mod model;
mod requests;
mod session;
mod subagents;
mod tools;
mod turn;
mod usage;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::sync::{mpsc, oneshot};
use vanish_contracts::{
    DateTimeUtc, ModelSelection, OrchestrationV2ApprovalCapabilities,
    OrchestrationV2CheckpointCapabilities, OrchestrationV2ContextCapabilities,
    OrchestrationV2ContextPart, OrchestrationV2IdentityCapabilities,
    OrchestrationV2NativeRefStrength as Strength, OrchestrationV2PlanningCapabilities,
    OrchestrationV2ProviderCapabilities, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderSessionStatus, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderThreadStatus, OrchestrationV2ProviderTurn,
    OrchestrationV2RuntimePolicyCapabilities, OrchestrationV2RuntimePolicyCapabilitiesEnforcement,
    OrchestrationV2SessionCapabilities, OrchestrationV2StreamingCapabilities,
    OrchestrationV2SubagentCapabilities, OrchestrationV2ThreadCapabilities,
    OrchestrationV2ToolCapabilities, OrchestrationV2TurnCapabilities, ProviderDriverKind,
    ProviderInstanceId, ProviderThreadId, ProviderTurnId, ThreadId,
};

pub use message::Skill;
pub use model::CompiledModel;

use self::session::{Actor, Command, Opening, new_thread};
use crate::Env;
use crate::model::{
    BoxFuture, ForkInput, OpenSession, Opened, ProviderAdapter, ProviderError, ProviderErrorKind,
    ProviderResult, ProviderSession, RequestAnswer, RollbackTarget, SessionWork, SteerInput,
    StoppedOutcome, TurnInput,
};
use crate::sessions::bridge::strong_ref;
use crate::sessions::mcp::McpSessions;

const DRIVER: &str = "claudeAgent";
/// How many records wait for the reader before the bridge stops reading the program.
const UPDATES: usize = 256;

/// One configured Claude account.
pub struct ClaudeConfig {
    pub instance_id: ProviderInstanceId,
    /// The worker that runs the official SDK.
    pub claude: vanish_claude::Claude,
    /// Which of the user's own configuration folders the program uses.
    pub account: vanish_claude::Account,
    /// The installed `claude`.
    pub executable: PathBuf,
    /// The instance's Claude settings (launch arguments already parsed).
    pub settings: Map<String, Value>,
    pub attachments_dir: PathBuf,
    /// Further folders the launch arguments let the program use (`--add-dir`).
    pub additional_directories: Vec<PathBuf>,
    /// The mode of the launch arguments, which wins over the thread's own.
    pub permission_mode: Option<vanish_claude::PermissionMode>,
    pub extra_args: Vec<(String, Option<String>)>,
    pub plugins: Vec<PathBuf>,
    pub append_system_prompt: Option<String>,
    pub subagent_prompt_cache_ttl: Option<String>,
    /// How much of a model's context the program fills before it compacts, when the user chose it.
    pub auto_compact_window: Option<u64>,
    /// Ask the user before an old, long conversation is compacted on resume.
    pub resume_compaction: bool,
}

/// What the bridge asks the app.
pub trait ClaudeApp: McpSessions {
    /// The model and options of a selection, from the model catalog.
    fn model(&self, selection: &ModelSelection) -> CompiledModel {
        CompiledModel::plain(selection)
    }

    /// The catalog's slug for a model the program names by its id.
    fn model_slug(&self, reported: &str) -> String {
        reported.to_owned()
    }

    /// Says how the program of a thread is started, such as in a control group of its own.
    fn place<'a>(
        &'a self,
        thread_id: &'a ThreadId,
        options: vanish_claude::SessionOptions,
    ) -> BoxFuture<'a, vanish_claude::SessionOptions> {
        let _ = thread_id;
        Box::pin(std::future::ready(options))
    }

    /// The program reported a subscription window, during a turn or between turns.
    fn usage_limit(&self, limit: &vanish_claude::event::RateLimit) {
        let _ = limit;
    }

    /// A process started in `cwd` and ran its `SessionStart` hooks, which may have changed the
    /// folder's skills and commands.
    fn session_started(&self, cwd: &str) {
        let _ = cwd;
    }

    /// The id of the next message sent to the program, where a replay needs the recorded one.
    fn message_uuid(&self) -> Option<String> {
        None
    }

    /// The skills of the folder, by name, for `$skill` mentions.
    fn skills<'a>(&'a self, cwd: Option<&'a str>) -> BoxFuture<'a, HashMap<String, Skill>> {
        let _ = cwd;
        Box::pin(async { HashMap::new() })
    }
}

pub(crate) struct Shared {
    env: Env,
    config: ClaudeConfig,
    app: Arc<dyn ClaudeApp>,
}

pub struct ClaudeAdapter {
    driver: ProviderDriverKind,
    shared: Arc<Shared>,
}

fn protocol(message: impl Into<String>) -> ProviderError {
    ProviderError::new(ProviderErrorKind::Protocol, message.into())
}

fn uuid_v4() -> ProviderResult<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|cause| protocol(format!("no random bytes: {cause}")))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

impl ClaudeAdapter {
    pub fn new(
        env: Env,
        config: ClaudeConfig,
        app: Arc<dyn ClaudeApp>,
    ) -> Result<Self, vanish_contracts::check::Invalid> {
        Ok(Self {
            driver: ProviderDriverKind::new(DRIVER)?,
            shared: Arc::new(Shared { env, config, app }),
        })
    }

    async fn open_session(&self, request: OpenSession) -> ProviderResult<Opened> {
        let config = &self.shared.config;
        let now = self.shared.env.clock.now();
        let cwd = request.runtime_policy.cwd.clone();
        let native_of = |thread: &OrchestrationV2ProviderThread| {
            thread
                .native_thread_ref
                .as_ref()
                .and_then(|r| r.native_id.clone())
        };
        let recorded = request.provider_thread.as_deref().and_then(native_of);
        let mut persisted = false;
        // An imported chat brings the program's conversation without a session record of ours.
        let resumes = request.resume_from_session.is_some() || request.imported_native_session;
        if let (true, Some(native_id), Some(cwd)) = (resumes, &recorded, &cwd) {
            persisted = self
                .has_conversation(native_id, cwd, request.imported_native_session)
                .await?;
        }
        let mut native_id = match recorded {
            Some(id) => id,
            None => match request.initial_native_thread_id.clone() {
                Some(id) => id,
                None => uuid_v4()?,
            },
        };
        let mut record = match request.provider_thread {
            Some(thread) => {
                let mut thread = *thread;
                thread.provider_session_id = Some(request.provider_session_id.clone());
                thread.status = OrchestrationV2ProviderThreadStatus::Idle;
                thread.updated_at = now;
                // The core's record of a new chat names no conversation yet.
                thread
                    .native_thread_ref
                    .get_or_insert_with(|| strong_ref(&self.driver, &native_id));
                thread
            }
            None => new_thread(
                &self.driver,
                &config.instance_id,
                &request.provider_session_id,
                &request.thread_id,
                &native_id,
                now,
            ),
        };
        let mut fork_from = None;
        if request.fork_native_session {
            // The original may be open elsewhere: continue in a copy.
            fork_from = Some(std::mem::replace(&mut native_id, uuid_v4()?));
            record.native_thread_ref = Some(strong_ref(&self.driver, &native_id));
        }

        let session = OrchestrationV2ProviderSession {
            id: request.provider_session_id.clone(),
            driver: self.driver.clone(),
            provider_instance_id: config.instance_id.clone(),
            status: OrchestrationV2ProviderSessionStatus::Ready,
            cwd: cwd.unwrap_or_default(),
            model: Some(request.model_selection.model.clone()),
            capabilities: capabilities(),
            startup_phase: None,
            startup_phase_thread_id: None,
            created_at: now,
            updated_at: now,
            last_error: None,
        };
        let (updates, receiver) = mpsc::channel(UPDATES);
        let (commands, inbox) = mpsc::channel(16);
        let pending_work = Arc::new(AtomicBool::new(false));
        let going_on = Arc::new(AtomicBool::new(false));
        let title = record
            .native_metadata
            .as_ref()
            .and_then(|m| m.title.clone())
            .flatten();
        let actor = Actor::new(Opening {
            shared: self.shared.clone(),
            thread_id: request.thread_id,
            session_id: request.provider_session_id,
            record: record.clone(),
            native_id,
            persisted,
            fork_from,
            selection: request.model_selection,
            title,
            updates,
            pending_work: pending_work.clone(),
            going_on: going_on.clone(),
        });
        tokio::spawn(actor.run(inbox));
        Ok(Opened {
            session: Arc::new(ClaudeSession {
                commands,
                pending_work,
                going_on,
            }),
            provider_thread: Box::new(record),
            provider_session: Box::new(session),
            updates: receiver,
        })
    }

    /// Whether the program still has a conversation to resume.
    async fn has_conversation(
        &self,
        native_id: &str,
        cwd: &str,
        imported: bool,
    ) -> ProviderResult<bool> {
        let config = &self.shared.config;
        let gone = |message: String| ProviderError::new(ProviderErrorKind::ResumeThread, message);
        match config
            .claude
            .session_messages(&config.account, native_id, Some(cwd.as_ref()))
            .await
        {
            Ok(Value::Array(messages)) if messages.is_empty() => Err(gone(format!(
                "Claude session {native_id} has no conversation to resume."
            ))),
            Ok(_) => Ok(true),
            Err(cause) if imported => Err(gone(cause.to_string())),
            // The program says so itself when the conversation is gone.
            Err(cause) => {
                tracing::warn!("reading the session's history: {cause}");
                Ok(false)
            }
        }
    }
}

impl ProviderAdapter for ClaudeAdapter {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.shared.config.instance_id
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.driver
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        capabilities()
    }

    fn open(&self, request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        Box::pin(self.open_session(request))
    }
}

struct ClaudeSession {
    commands: mpsc::Sender<Command>,
    pending_work: Arc<AtomicBool>,
    /// The program is about to go on by itself, or already did.
    going_on: Arc<AtomicBool>,
}

impl ClaudeSession {
    fn ask<'a, T: Send + 'a>(
        &'a self,
        command: impl FnOnce(oneshot::Sender<ProviderResult<T>>) -> Command + Send + 'a,
    ) -> BoxFuture<'a, ProviderResult<T>> {
        Box::pin(async move {
            let stopped = || {
                ProviderError::new(
                    ProviderErrorKind::SessionStopped,
                    "The Claude session has ended.".to_owned(),
                )
            };
            let (answer, receiver) = oneshot::channel();
            self.commands
                .send(command(answer))
                .await
                .map_err(|_| stopped())?;
            receiver.await.map_err(|_| stopped())?
        })
    }
}

impl ProviderSession for ClaudeSession {
    fn start_turn(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        self.ask(|answer| Command::StartTurn(Box::new(turn), answer))
    }

    fn compact(&self, mut turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        "/compact".clone_into(&mut turn.message.text);
        turn.inline_context_length = 0;
        self.start_turn(turn)
    }

    fn steer(&self, input: SteerInput) -> BoxFuture<'_, ProviderResult<()>> {
        self.ask(|answer| Command::Steer(Box::new(input), answer))
    }

    fn interrupt(
        &self,
        provider_turn_id: ProviderTurnId,
        _request_runtime_restart: bool,
    ) -> BoxFuture<'_, ProviderResult<()>> {
        // A stop ends the process either way.
        self.ask(|answer| Command::Interrupt(provider_turn_id, answer))
    }

    fn respond(&self, input: RequestAnswer) -> BoxFuture<'_, ProviderResult<()>> {
        self.ask(|answer| Command::Respond(Box::new(input), answer))
    }

    fn fork(
        &self,
        input: ForkInput,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        let forked = self.ask(|answer| Command::Fork(Box::new(input), answer));
        Box::pin(async move { forked.await.map(|thread| *thread) })
    }

    fn rollback(
        &self,
        target: RollbackTarget,
        _: Vec<OrchestrationV2ProviderTurn>,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        let back = self.ask(|answer| Command::Rollback(Box::new(target), answer));
        Box::pin(async move { back.await.map(|thread| *thread) })
    }

    fn close(&self) -> BoxFuture<'_, ProviderResult<()>> {
        self.ask(Command::Close)
    }

    fn release_continuation(&self, _provider_thread_id: ProviderThreadId) -> BoxFuture<'_, ()> {
        let released = self.ask(Command::ReleaseContinuation);
        Box::pin(async move {
            // A session that has ended holds nothing.
            let _ = released.await;
        })
    }

    fn stop_task(&self, task_id: String) -> BoxFuture<'_, ProviderResult<()>> {
        self.ask(|answer| Command::StopTask(task_id, answer))
    }

    fn stop_subagent(
        &self,
        native_task_id: String,
        requested_at: Option<DateTimeUtc>,
    ) -> BoxFuture<'_, ProviderResult<Option<StoppedOutcome>>> {
        self.ask(move |answer| Command::StopSubagent(native_task_id, requested_at, answer))
    }

    fn apply_model_selection(
        &self,
        selection: ModelSelection,
    ) -> BoxFuture<'_, ProviderResult<()>> {
        self.ask(|answer| Command::ApplySelection(Box::new(selection), answer))
    }

    fn apply_title(&self, title: String) -> BoxFuture<'_, ProviderResult<()>> {
        self.ask(|answer| Command::ApplyTitle(title, answer))
    }

    fn start_mcp_sign_in(&self, server: String) -> BoxFuture<'_, ProviderResult<Option<String>>> {
        self.ask(|answer| Command::StartMcpSignIn(server, answer))
    }

    fn complete_mcp_sign_in(
        &self,
        server: String,
        callback_url: String,
    ) -> BoxFuture<'_, ProviderResult<()>> {
        self.ask(|answer| Command::CompleteMcpSignIn(server, callback_url, answer))
    }

    fn reconnect_mcp_server(&self, server: String) -> BoxFuture<'_, ProviderResult<()>> {
        self.ask(|answer| Command::ReconnectMcpServer(server, answer))
    }

    fn await_background_tasks(
        &self,
        task_ids: Vec<String>,
        awaited: bool,
        needs_user_action: bool,
    ) -> BoxFuture<'_, ProviderResult<Vec<String>>> {
        self.ask(move |answer| Command::AwaitTasks(task_ids, awaited, needs_user_action, answer))
    }

    fn needs_own_turn(&self, text: String) -> BoxFuture<'_, bool> {
        let needed = self.ask(|answer| Command::NeedsOwnTurn(text, answer));
        Box::pin(async move { needed.await.unwrap_or(false) })
    }

    fn context_parts(
        &self,
    ) -> BoxFuture<'_, ProviderResult<Option<Vec<OrchestrationV2ContextPart>>>> {
        self.ask(Command::ContextParts)
    }

    fn work(&self) -> BoxFuture<'_, Option<SessionWork>> {
        let pending = self.pending_work.load(Ordering::Relaxed);
        Box::pin(async move {
            Some(SessionWork {
                background: Some(pending),
                detached: None,
            })
        })
    }

    fn processes(&self) -> BoxFuture<'_, Option<Vec<u32>>> {
        let processes = self.ask(Command::Processes);
        Box::pin(async move { processes.await.ok().flatten() })
    }

    fn releases_on_network_change(&self) -> bool {
        !self.going_on.load(Ordering::Relaxed)
    }

    fn background_tasks_end_with_process(&self) -> bool {
        true
    }

    fn completed_idle_timeout(&self) -> Option<Duration> {
        Some(Duration::ZERO)
    }
}

fn capabilities() -> OrchestrationV2ProviderCapabilities {
    OrchestrationV2ProviderCapabilities {
        sessions: OrchestrationV2SessionCapabilities {
            supports_multiple_provider_threads_per_session: false,
            supports_model_switch_in_session: true,
            supports_provider_switching_via_handoff: true,
            supports_runtime_mode_switch_in_session: false,
            pending_requests_survive_restart: false,
        },
        threads: OrchestrationV2ThreadCapabilities {
            can_create_empty_thread: true,
            can_read_thread_snapshot: false,
            can_rollback_thread: true,
            can_fork_thread: true,
            can_fork_from_turn: true,
            can_fork_while_source_running: Some(true),
            can_fork_from_subagent_thread: false,
            exposes_native_thread_id: true,
        },
        turns: OrchestrationV2TurnCapabilities {
            supports_native_goals: None,
            exposes_native_turn_id: false,
            emits_turn_started: true,
            emits_turn_completed: true,
            supports_interrupt: true,
            supports_native_resume: Some(true),
            supports_active_steering: true,
            active_steering_interrupts_tools: Some(false),
            active_steering_accepts_attachments: None,
            active_steering_during_compaction: Some(true),
            supports_steering_by_interrupt_restart: false,
            supports_queued_messages: true,
            terminal_status_quality: Strength::Strong,
        },
        streaming: OrchestrationV2StreamingCapabilities {
            streams_assistant_text: true,
            streams_reasoning: true,
            streams_tool_output: false,
            streams_plan_text: false,
            emits_message_completed: true,
        },
        tools: OrchestrationV2ToolCapabilities {
            exposes_tool_item_ids: true,
            emits_tool_started: true,
            emits_tool_completed: true,
            emits_tool_output: true,
            supports_mcp_tools: true,
            supports_dynamic_tool_callbacks: true,
            supports_background_wait: Some(true),
        },
        approvals: OrchestrationV2ApprovalCapabilities {
            supports_command_approval: true,
            supports_file_read_approval: true,
            supports_file_change_approval: true,
            supports_apply_patch_approval: false,
            approvals_have_native_request_ids: true,
            approval_callbacks_are_live_only: true,
            approvals_can_originate_from_subagents: true,
        },
        planning: OrchestrationV2PlanningCapabilities {
            emits_plan_updated: true,
            emits_todo_list: true,
            emits_proposed_plan: true,
            supports_structured_questions: true,
            plan_deltas_have_item_ids: false,
        },
        subagents: OrchestrationV2SubagentCapabilities {
            supports_subagents: true,
            exposes_subagent_thread_ids: false,
            emits_subagent_lifecycle: true,
            can_wait_for_subagents: false,
            can_close_subagents: false,
            can_fork_subagent_thread: false,
        },
        context: OrchestrationV2ContextCapabilities {
            accepts_system_context: true,
            accepts_developer_context: true,
            accepts_synthetic_user_context: true,
            can_generate_summaries: true,
            can_consume_handoff_summaries: true,
            supports_delta_handoff: true,
            supports_full_thread_handoff: true,
            max_recommended_handoff_chars: None,
            reports_parts: Some(true),
        },
        checkpointing: OrchestrationV2CheckpointCapabilities {
            app_can_checkpoint_filesystem: true,
            supports_nested_checkpoint_scopes: true,
            provider_can_rollback_conversation: true,
            provider_rollback_returns_snapshot: true,
            provider_can_read_conversation_snapshot: false,
        },
        identity: OrchestrationV2IdentityCapabilities {
            native_thread_ids: Strength::Strong,
            native_turn_ids: Strength::Weak,
            native_item_ids: Strength::Strong,
            native_request_ids: Strength::Strong,
        },
        runtime_policy: OrchestrationV2RuntimePolicyCapabilities {
            enforcement: OrchestrationV2RuntimePolicyCapabilitiesEnforcement::Native,
        },
    }
}
