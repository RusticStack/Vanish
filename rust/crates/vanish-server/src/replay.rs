//! "Replay (dev)": a made-up agent inside the server, for tests and for looking at screens. It
//! starts no program and asks nobody. A server that offers it runs no other account.
//!
//! Its models are what it does: `reply`, `command`, `slow` and `fail`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    OrchestrationV2NativeRefStrength, OrchestrationV2ProviderCapabilities,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn, OrchestrationV2ProviderTurnStatus,
    ProviderDriverKind, ProviderInstanceId, ProviderInstanceMutation, ProviderTurnId,
    ServerSettingsPatch,
};
use vanish_core::Env;
use vanish_core::ids;
use vanish_core::model::{
    BoxFuture, ForkInput, OpenSession, Opened, ProviderAdapter, ProviderError, ProviderErrorKind,
    ProviderResult, ProviderSession, RequestAnswer, RollbackTarget, SteerInput, SteerStatus,
    TerminalStatus, TurnInput, Update,
};
use vanish_core::sessions::bridge::{
    Failure, ItemPositions, TextItem, TextKind, TurnScope, provider_failure, strong_ref, terminal,
};
use vanish_providers::replay::Scene;
use vanish_settings::settings::Settings;

const ENV: &str = "VANISH_REPLAY";
/// Lets a development build use the accounts of whoever runs it.
const REAL_ACCOUNTS: &str = "VANISH_REAL_ACCOUNTS";

/// Names a folder with fakes of the vendors' programs for a development build. Its `home` is the
/// home folder of the server and its accounts, and nothing outside of it is started or read.
const FAKE_PROGRAMS: &str = "VANISH_FAKE_PROGRAMS";

/// Whose accounts this server works with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Accounts {
    /// Nobody's: it runs the replay agent and nothing else.
    Replay,
    /// Those of the fake programs in this folder.
    Fakes(PathBuf),
    /// Those of whoever runs it.
    Real,
}

impl Accounts {
    /// A development build stays away from real accounts unless it is told otherwise, so that no
    /// test and no screenshot reaches them.
    pub(crate) fn choose(variable: impl Fn(&str) -> Option<String>) -> Self {
        Self::decide(cfg!(debug_assertions), variable)
    }

    fn decide(development: bool, variable: impl Fn(&str) -> Option<String>) -> Self {
        let is_set = |name| variable(name).is_some_and(|value| value == "1");
        if is_set(ENV) {
            return Self::Replay;
        }
        if !development {
            return Self::Real;
        }
        match variable(FAKE_PROGRAMS).map(PathBuf::from) {
            Some(folder) if folder.is_absolute() => Self::Fakes(folder),
            None if is_set(REAL_ACCOUNTS) => Self::Real,
            _ => Self::Replay,
        }
    }

    pub(crate) fn fakes(&self) -> Option<&Path> {
        match self {
            Self::Fakes(folder) => Some(folder),
            Self::Replay | Self::Real => None,
        }
    }
}

const NAME: &str = "Replay (dev)";
const ID: &str = "devReplay";
const MODELS: [(&str, &str); 4] = [
    ("reply", "Reply"),
    ("command", "Command, then reply"),
    ("slow", "Slow reply"),
    ("fail", "Fail"),
];

/// An account in the settings, so that it can be turned off like the others. Kept as it is when
/// it is there.
pub(crate) fn offer(settings: &Settings) -> Result<(), String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let current = settings.get().map_err(|error| text(&error))?;
    if current.provider_instances.keys().any(|id| id.as_str() == ID) {
        return Ok(());
    }
    let account: ProviderInstanceMutation = serde_json::from_value(json!({
        "operation": "upsert",
        "instanceId": ID,
        "instance": { "displayName": NAME, "driver": ID, "enabled": true },
    }))
    .map_err(|error| text(&error))?;
    settings
        .update_provider_instance(&account, &ServerSettingsPatch::default())
        .map_err(|error| text(&error))?;
    Ok(())
}

type Sender = mpsc::Sender<ProviderResult<Update>>;

fn protocol(error: impl std::fmt::Display) -> ProviderError {
    ProviderError::new(ProviderErrorKind::Protocol, error.to_string())
}

fn record<T: DeserializeOwned>(value: Value) -> ProviderResult<T> {
    serde_json::from_value(value).map_err(protocol)
}

/// What the list of models shows.
pub(crate) fn scenes() -> Vec<Scene> {
    let scene = |(id, name): &(&str, &str)| Scene {
        id: (*id).to_owned(),
        name: (*name).to_owned(),
    };
    MODELS.iter().map(scene).collect()
}

pub(crate) struct Replay {
    env: Env,
    instance: ProviderInstanceId,
    driver: ProviderDriverKind,
    capabilities: OrchestrationV2ProviderCapabilities,
}

impl Replay {
    pub(crate) fn new(env: Env) -> ProviderResult<Self> {
        Ok(Self {
            env,
            instance: record(ID.into())?,
            driver: record(ID.into())?,
            capabilities: record(json!({
                "sessions": {
                    "supportsMultipleProviderThreadsPerSession": false,
                    "supportsModelSwitchInSession": true,
                    "supportsProviderSwitchingViaHandoff": true,
                    "supportsRuntimeModeSwitchInSession": true,
                    "pendingRequestsSurviveRestart": false,
                },
                "threads": {
                    "canCreateEmptyThread": true,
                    "canReadThreadSnapshot": false,
                    "canRollbackThread": false,
                    "canForkThread": false,
                    "canForkFromTurn": false,
                    "canForkWhileSourceRunning": false,
                    "canForkFromSubagentThread": false,
                    "exposesNativeThreadId": true,
                },
                "turns": {
                    "exposesNativeTurnId": true,
                    "emitsTurnStarted": true,
                    "emitsTurnCompleted": true,
                    "supportsInterrupt": true,
                    "supportsNativeResume": true,
                    "supportsActiveSteering": true,
                    "supportsSteeringByInterruptRestart": false,
                    "supportsQueuedMessages": true,
                    "terminalStatusQuality": "strong",
                },
                "streaming": {
                    "streamsAssistantText": true,
                    "streamsReasoning": true,
                    "streamsToolOutput": true,
                    "streamsPlanText": false,
                    "emitsMessageCompleted": true,
                },
                "tools": {
                    "exposesToolItemIds": true,
                    "emitsToolStarted": true,
                    "emitsToolCompleted": true,
                    "emitsToolOutput": true,
                    "supportsMcpTools": false,
                    "supportsDynamicToolCallbacks": false,
                },
                "approvals": {
                    "supportsCommandApproval": false,
                    "supportsFileReadApproval": false,
                    "supportsFileChangeApproval": false,
                    "supportsApplyPatchApproval": false,
                    "approvalsHaveNativeRequestIds": false,
                    "approvalCallbacksAreLiveOnly": true,
                    "approvalsCanOriginateFromSubagents": false,
                },
                "planning": {
                    "emitsPlanUpdated": false,
                    "emitsTodoList": false,
                    "emitsProposedPlan": false,
                    "supportsStructuredQuestions": false,
                    "planDeltasHaveItemIds": false,
                },
                "subagents": {
                    "supportsSubagents": false,
                    "exposesSubagentThreadIds": false,
                    "emitsSubagentLifecycle": false,
                    "canWaitForSubagents": false,
                    "canCloseSubagents": false,
                    "canForkSubagentThread": false,
                },
                "context": {
                    "acceptsSystemContext": false,
                    "acceptsDeveloperContext": false,
                    "acceptsSyntheticUserContext": true,
                    "canGenerateSummaries": false,
                    "canConsumeHandoffSummaries": true,
                    "supportsDeltaHandoff": true,
                    "supportsFullThreadHandoff": true,
                    "maxRecommendedHandoffChars": null,
                },
                "checkpointing": {
                    "appCanCheckpointFilesystem": true,
                    "supportsNestedCheckpointScopes": true,
                    "providerCanRollbackConversation": false,
                    "providerRollbackReturnsSnapshot": false,
                    "providerCanReadConversationSnapshot": false,
                },
                "identity": {
                    "nativeThreadIds": "strong",
                    "nativeTurnIds": "strong",
                    "nativeItemIds": "strong",
                    "nativeRequestIds": "strong",
                },
                "runtimePolicy": { "enforcement": "native" },
            }))?,
        })
    }

    fn opened(&self, request: OpenSession) -> ProviderResult<Opened> {
        let now = self.env.clock.now();
        let session_id = request.provider_session_id;
        let provider_thread = match request.provider_thread {
            Some(mut thread) => {
                thread.provider_session_id = Some(session_id.clone());
                thread.updated_at = now;
                thread
            }
            None => {
                let native = format!("replay:{}", request.thread_id);
                Box::new(record(json!({
                    "id": ids::provider_thread(&self.driver, None, &native),
                    "driver": self.driver,
                    "providerInstanceId": self.instance,
                    "providerSessionId": session_id,
                    "appThreadId": request.thread_id,
                    "ownerNodeId": null,
                    "nativeThreadRef": strong_ref(&self.driver, &native),
                    "nativeConversationHeadRef": null,
                    "status": "idle",
                    "firstRunOrdinal": null,
                    "lastRunOrdinal": null,
                    "handoffIds": [],
                    "forkedFrom": null,
                    "createdAt": now,
                    "updatedAt": now,
                }))?)
            }
        };
        let provider_session = record(json!({
            "id": session_id,
            "driver": self.driver,
            "providerInstanceId": self.instance,
            "status": "ready",
            "cwd": request.runtime_policy.cwd.unwrap_or_default(),
            "model": request.model_selection.model,
            "capabilities": self.capabilities,
            "createdAt": now,
            "updatedAt": now,
            "lastError": null,
        }))?;
        let (updates, receiver) = mpsc::channel(64);
        Ok(Opened {
            session: Arc::new(Session {
                env: self.env.clone(),
                driver: self.driver.clone(),
                updates: Mutex::new(Some(updates)),
                turn: Mutex::default(),
            }),
            provider_thread,
            provider_session: Box::new(provider_session),
            updates: receiver,
        })
    }
}

impl ProviderAdapter for Replay {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.instance
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.driver
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        self.capabilities.clone()
    }

    fn continuation_key(&self) -> Option<String> {
        Some(format!("{ID}:{ID}"))
    }

    fn open(&self, request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        Box::pin(std::future::ready(self.opened(request)))
    }
}

struct Session {
    env: Env,
    driver: ProviderDriverKind,
    /// None once closed.
    updates: Mutex<Option<Sender>>,
    /// Interrupts the running turn.
    turn: Mutex<CancellationToken>,
}

fn unsupported<'a, T: Send + 'a>(what: &'static str) -> BoxFuture<'a, ProviderResult<T>> {
    let error = protocol(format!("The replay agent does not support {what}."));
    Box::pin(std::future::ready(Err(error)))
}

impl Session {
    fn sender(&self) -> ProviderResult<Sender> {
        let updates = self.updates.lock().unwrap_or_else(PoisonError::into_inner);
        updates.clone().ok_or_else(|| {
            ProviderError::new(ProviderErrorKind::SessionStopped, "The replay agent has stopped.")
        })
    }
}

impl ProviderSession for Session {
    fn start_turn(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let updates = self.sender()?;
            let interrupted = CancellationToken::new();
            *self.turn.lock().unwrap_or_else(PoisonError::into_inner) = interrupted.clone();
            let playing = Playing::new(self.env.clone(), self.driver.clone(), turn, updates);
            tokio::spawn(playing.play(interrupted));
            Ok(())
        })
    }

    fn steer(&self, input: SteerInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            let read = Update::SteerUpdated {
                driver: self.driver.clone(),
                thread_id: input.message.origin.thread_id.clone(),
                run_id: input.run_id,
                message_id: input.message.message_id,
                status: SteerStatus::Completed,
                at_prompt_start: None,
            };
            self.sender()?.send(Ok(read)).await.map_err(protocol)
        })
    }

    fn interrupt(&self, _: ProviderTurnId, _: bool) -> BoxFuture<'_, ProviderResult<()>> {
        self.turn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cancel();
        Box::pin(std::future::ready(Ok(())))
    }

    fn respond(&self, _: RequestAnswer) -> BoxFuture<'_, ProviderResult<()>> {
        unsupported("answers")
    }

    fn fork(&self, _: ForkInput) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        unsupported("forks")
    }

    fn rollback(
        &self,
        _: RollbackTarget,
        _: Vec<OrchestrationV2ProviderTurn>,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        unsupported("rewinding")
    }

    fn close(&self) -> BoxFuture<'_, ProviderResult<()>> {
        self.updates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        self.turn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cancel();
        Box::pin(std::future::ready(Ok(())))
    }
}

/// One turn being acted out.
struct Playing {
    env: Env,
    scope: TurnScope,
    record: OrchestrationV2ProviderTurn,
    run_ordinal: u64,
    model: String,
    asked: String,
    positions: ItemPositions,
    updates: Sender,
}

/// The session is gone or the turn was stopped.
struct Over;

impl Playing {
    fn new(env: Env, driver: ProviderDriverKind, turn: TurnInput, updates: Sender) -> Self {
        let native = format!("replay:{}", turn.attempt_id);
        let id = ids::provider_turn(&driver, &native);
        let record = OrchestrationV2ProviderTurn {
            id: id.clone(),
            provider_thread_id: turn.provider_thread.id.clone(),
            node_id: turn.root_node_id.clone(),
            run_attempt_id: Some(turn.attempt_id),
            native_turn_ref: Some(strong_ref(&driver, &native)),
            native_thread_ref: None,
            ordinal: turn.provider_turn_ordinal,
            status: OrchestrationV2ProviderTurnStatus::Running,
            started_at: Some(env.clock.now()),
            completed_at: None,
            token_usage: None,
            turn_token_usage: None,
            model: None,
            prompt_dropped: None,
        };
        Self {
            env,
            scope: TurnScope {
                driver,
                thread_id: turn.app_thread.id,
                run_id: Some(turn.run_id),
                provider_thread_id: turn.provider_thread.id,
                provider_turn_id: id,
                parent_node_id: turn.root_node_id.clone(),
                root_node_id: turn.root_node_id,
            },
            record,
            run_ordinal: turn.run_ordinal,
            model: turn.model_selection.model,
            asked: turn.message.text,
            positions: ItemPositions::new(turn.provider_turn_ordinal),
            updates,
        }
    }

    async fn send(&self, update: Update) -> Result<(), Over> {
        self.updates.send(Ok(update)).await.map_err(|_| Over)
    }

    async fn send_turn(&self) -> Result<(), Over> {
        self.send(Update::ProviderTurnUpdated {
            driver: self.scope.driver.clone(),
            thread_id: Some(self.scope.thread_id.clone()),
            provider_turn: Box::new(self.record.clone()),
            retained_runtime_request_ids: None,
        })
        .await
    }

    async fn play(mut self, interrupted: CancellationToken) {
        if self.send_turn().await.is_err() {
            return;
        }
        let acted = tokio::select! {
            () = interrupted.cancelled() => None,
            acted = self.act() => Some(acted),
        };
        let (turn, status) = match acted {
            Some(Err(Over)) => return,
            None => (
                OrchestrationV2ProviderTurnStatus::Interrupted,
                TerminalStatus::Interrupted,
            ),
            Some(Ok(())) if self.model == "fail" => (
                OrchestrationV2ProviderTurnStatus::Failed,
                TerminalStatus::Failed,
            ),
            Some(Ok(())) => (
                OrchestrationV2ProviderTurnStatus::Completed,
                TerminalStatus::Completed,
            ),
        };
        self.record.status = turn;
        self.record.completed_at = Some(self.env.clock.now());
        let failure = (status == TerminalStatus::Failed).then(|| {
            provider_failure(&Failure {
                message: Some("The replay agent was asked to fail."),
                ..Failure::default()
            })
        });
        // Nobody listens any more when these are not taken.
        let _ = self.send_turn().await;
        let ended = terminal(&self.scope, self.run_ordinal, status, failure);
        let _ = self.send(Update::TurnTerminal(Box::new(ended))).await;
    }

    async fn act(&mut self) -> Result<(), Over> {
        match self.model.as_str() {
            "fail" => return Ok(()),
            "command" => self.command().await?,
            _ => {}
        }
        let pause = if self.model == "slow" { 200 } else { 10 };
        let answer = format!(
            "You wrote: {}\n\nThis is the replay agent. It starts no program and reads no \
             file; its answers show how a chat looks while an agent writes. \n\n\
             - A list\n- with **bold** words\n- and `code`\n",
            self.asked
        );
        let words: Vec<&str> = answer.split_inclusive(' ').collect();
        let mut text = String::new();
        for (at, word) in words.iter().enumerate() {
            text.push_str(word);
            self.say(&text, at + 1 == words.len()).await?;
            tokio::time::sleep(Duration::from_millis(pause)).await;
        }
        Ok(())
    }

    fn native(&self, item: &str) -> String {
        format!("{}:{item}", self.scope.provider_turn_id)
    }

    async fn say(&mut self, text: &str, completed: bool) -> Result<(), Over> {
        let now = self.env.clock.now();
        let native = self.native("answer");
        let item = TextItem {
            native_item_id: &native,
            strength: OrchestrationV2NativeRefStrength::Strong,
            position: self.positions.get(&native, now),
            text,
            completed,
            kind: TextKind::ANSWER,
        };
        for update in self.scope.text(&item, now) {
            self.send(update).await?;
        }
        Ok(())
    }

    /// A command that never runs.
    async fn command(&mut self) -> Result<(), Over> {
        use vanish_contracts::OrchestrationV2TurnItemStatus as Status;
        let native = self.native("command");
        for (status, output) in [
            (Status::Running, None),
            (Status::Completed, Some("one\ntwo\nthree\n")),
        ] {
            let now = self.env.clock.now();
            let position = self.positions.get(&native, now);
            let (node, base) = self.scope.tool(&native, position, status, now);
            self.send(node).await?;
            let mut item = json!({
                "type": "command_execution",
                "id": base.id,
                "threadId": base.thread_id,
                "runId": base.run_id,
                "nodeId": base.node_id,
                "providerThreadId": base.provider_thread_id,
                "providerTurnId": base.provider_turn_id,
                "nativeItemRef": base.native_item_ref,
                "parentItemId": null,
                "ordinal": base.ordinal,
                "status": base.status,
                "title": null,
                "startedAt": base.started_at,
                "completedAt": base.completed_at,
                "updatedAt": base.updated_at,
                "input": "count to three",
            });
            if let Some(output) = output {
                item["output"] = output.into();
                item["exitCode"] = 0.into();
            }
            match serde_json::from_value(item) {
                Ok(item) => self.send(self.scope.item_update(item)).await?,
                Err(error) => tracing::error!(%error, "the replay agent's command is malformed"),
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_development_build_keeps_away_from_real_accounts() {
        let decide = |development, set: &[(&str, &str)]| {
            Accounts::decide(development, |name| {
                let (_, value) = set.iter().find(|(known, _)| *known == name)?;
                Some((*value).to_owned())
            })
        };
        let folder = if cfg!(windows) { r"C:\fakes" } else { "/fakes" };
        let fakes = (FAKE_PROGRAMS, folder);
        assert_eq!(decide(true, &[]), Accounts::Replay);
        assert_eq!(decide(true, &[(REAL_ACCOUNTS, "1")]), Accounts::Real);
        assert_eq!(
            decide(true, &[(ENV, "1"), (REAL_ACCOUNTS, "1")]),
            Accounts::Replay
        );
        assert_eq!(
            decide(true, &[(ENV, "0"), (REAL_ACCOUNTS, "0")]),
            Accounts::Replay
        );
        assert_eq!(decide(false, &[]), Accounts::Real);
        assert_eq!(decide(false, &[(ENV, "1")]), Accounts::Replay);
        assert_eq!(decide(false, &[(ENV, "0")]), Accounts::Real);

        assert_eq!(decide(true, &[fakes]), Accounts::Fakes(folder.into()));
        assert_eq!(
            decide(true, &[fakes, (REAL_ACCOUNTS, "1")]),
            Accounts::Fakes(folder.into())
        );
        assert_eq!(decide(true, &[fakes, (ENV, "1")]), Accounts::Replay);
        assert_eq!(decide(false, &[fakes]), Accounts::Real);
        // Not a folder, but not a wish for real accounts either.
        for value in ["", "1", "fakes"] {
            let set = [(FAKE_PROGRAMS, value), (REAL_ACCOUNTS, "1")];
            assert_eq!(decide(true, &set), Accounts::Replay, "{value:?}");
        }
    }
}
