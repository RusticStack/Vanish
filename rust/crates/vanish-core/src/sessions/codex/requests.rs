//! What Codex waits for the user to answer: approvals and questions.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};
use tokio::time::Instant;
use vanish_codex::{ApprovalKind, ApprovalRequest, Decision, McpTool, QuestionRequest};
use vanish_contracts::{
    CodexMcpToolApproval, DateTimeUtc, OrchestrationV2ExecutionNodeKind as NodeKind,
    OrchestrationV2NativeRefStrength, OrchestrationV2RuntimeRequest,
    OrchestrationV2TurnItemStatus as Status, ProviderApprovalDecision, RuntimeRequestId,
};

use super::config::{VANISH_DIRECT_SERVER, VANISH_SERVER};
use super::items::str_of;
use super::state::State;
use super::turns::Turn;
use crate::ids;
use crate::model::{IdRequest, ProviderError, ProviderErrorKind, RequestAnswer, Update};
use crate::sessions::bridge::{ItemBase, strong_ref, turn_item, weak_ref};
use crate::sessions::presentation::vanish_tool_id;

#[derive(Default)]
pub(super) struct SessionRequests {
    pending: HashMap<RuntimeRequestId, Pending>,
}

impl SessionRequests {
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

struct Pending {
    /// What Codex calls the request.
    native: String,
    turn_id: String,
    kind: PendingKind,
}

enum PendingKind {
    Approval {
        kind: &'static str,
        /// A Vanish server's confirmation: "always" is Vanish's to remember, not Codex's.
        own_server: bool,
        project: Option<CodexMcpToolApproval>,
    },
    Questions,
}

/// The answer to send to Codex.
pub(super) struct Reply {
    pub native: String,
    pub answer: Answer,
    /// An approval to remember for the project, and the turn to tell when that fails.
    pub remember: Option<(CodexMcpToolApproval, String)>,
}

pub(super) enum Answer {
    Decision(Decision),
    Questions(BTreeMap<String, Value>),
}

fn request_kind(kind: ApprovalKind) -> &'static str {
    match kind {
        ApprovalKind::Command => "command",
        ApprovalKind::FileRead => "file-read",
        ApprovalKind::FileChange => "file-change",
        ApprovalKind::McpElicitation => "mcp-elicitation",
    }
}

fn read<T: serde::de::DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value)
        .inspect_err(|error| tracing::warn!(%error, "unreadable Codex request"))
        .ok()
}

fn decision(decision: ProviderApprovalDecision) -> Decision {
    match decision {
        ProviderApprovalDecision::Accept => Decision::Accept,
        ProviderApprovalDecision::AcceptForSession => Decision::AcceptForSession,
        ProviderApprovalDecision::AcceptAlways => Decision::AcceptAlways,
        ProviderApprovalDecision::Decline => Decision::Decline,
        ProviderApprovalDecision::Cancel => Decision::Cancel,
    }
}

struct Records {
    updates: [Update; 3],
    request_id: RuntimeRequestId,
}

impl State {
    /// The active turn a request names, or else the thread's.
    fn request_turn(&self, thread_id: Option<&str>, turn_id: Option<&str>) -> Option<String> {
        match turn_id {
            Some(turn_id) => self
                .turns
                .get(turn_id)
                .filter(|turn| turn.is_active())
                .map(|turn| turn.native_id.clone()),
            None => self
                .turns
                .values()
                .find(|turn| turn.is_active() && Some(turn.native_thread_id.as_str()) == thread_id)
                .map(|turn| turn.native_id.clone()),
        }
    }

    /// The run's turn above `turn_id`, and the direct child of it that leads there.
    fn owner_turn(&self, turn_id: &str) -> (String, Option<String>) {
        let mut owner = turn_id.to_owned();
        let mut child = None;
        for _ in 0..32 {
            let Some(thread) = self
                .turns
                .get(&owner)
                .and_then(|turn| turn.subagent.clone())
            else {
                break;
            };
            let Some(parent) = self.subagents.parent_turn(&thread) else {
                break;
            };
            if !self.turns.contains_key(parent) {
                break;
            }
            owner = parent.to_owned();
            child = Some(thread);
        }
        (owner, child)
    }

    /// Answers a request that cannot be shown to anyone.
    fn cancel_request(&mut self, native: String) {
        let codex = self.codex.clone();
        self.spawn(async move {
            if let Err(error) = codex.resolve_approval(&native, Decision::Cancel).await {
                tracing::warn!(%error, "could not cancel a Codex request");
            }
            Box::new(|_: &mut State| {}) as super::state::Job
        });
    }

    fn accept_request(&mut self, native: String) {
        let codex = self.codex.clone();
        self.spawn(async move {
            if let Err(error) = codex.resolve_approval(&native, Decision::Accept).await {
                tracing::warn!(%error, "could not accept a remembered Codex request");
            }
            Box::new(|_: &mut State| {}) as super::state::Job
        });
    }

    pub(super) fn approval_requested(
        &mut self,
        thread_id: Option<&str>,
        turn_id: Option<&str>,
        request: ApprovalRequest,
    ) {
        let native = request.request_id.clone();
        let Some(turn_id) = self.request_turn(thread_id, turn_id) else {
            self.cancel_request(native);
            return;
        };
        let (owner_id, child) = self.owner_turn(&turn_id);
        let subagent_node = child.and_then(|thread| self.subagents.node_of(&thread));
        let now = self.now();
        let driver = self.shared.driver.clone();
        let Some(owner) = self.turns.get(&owner_id) else {
            self.cancel_request(native);
            return;
        };
        let token = owner.session;
        let elicitation = request.kind == ApprovalKind::McpElicitation;
        // A confirmation is named after its server; a URL one of Vanish does not exist.
        let own_server = elicitation
            && [VANISH_SERVER, VANISH_DIRECT_SERVER].iter().any(|server| {
                request
                    .mcp
                    .as_ref()
                    .is_some_and(|mcp| mcp.server == *server)
                    || native == format!("mcp-elicitation:{server}")
            });
        let project = own_server
            .then(|| self.project_approval(owner, request.mcp.as_ref()))
            .flatten();
        if let Some(project) = &project
            && self
                .shared
                .env
                .settings
                .settings()
                .codex_mcp_tool_approvals
                .contains(project)
        {
            self.accept_request(native);
            return;
        }
        let Some(records) = self.approval_records(
            &owner_id,
            subagent_node,
            &request,
            own_server,
            project.is_some(),
            now,
            &driver,
        ) else {
            self.cancel_request(native);
            return;
        };
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        session.requests.pending.insert(
            records.request_id,
            Pending {
                native,
                turn_id: owner_id,
                kind: PendingKind::Approval {
                    kind: request_kind(request.kind),
                    own_server,
                    project,
                },
            },
        );
        self.emit_all(token, records.updates);
    }

    /// The approval of a Vanish tool that the project can remember.
    fn project_approval(
        &self,
        turn: &Turn,
        tool: Option<&McpTool>,
    ) -> Option<CodexMcpToolApproval> {
        let tool = tool?;
        let session = self.sessions.get(&turn.session)?;
        if !session.loaded.has_vanish_mcp || vanish_tool_id(&tool.tool) != Some(tool.tool.as_str())
        {
            return None;
        }
        let server = match tool.server.as_str() {
            "vanish" => "vanish",
            "vanish-direct" => "vanish-direct",
            _ => return None,
        };
        read(json!({
            "projectId": turn.app_thread.project_id,
            "instanceId": self.shared.config.instance_id,
            "server": server,
            "tool": tool.tool,
        }))
    }

    #[expect(clippy::too_many_arguments, reason = "the parts of one request")]
    fn approval_records(
        &mut self,
        turn_id: &str,
        subagent_node: Option<vanish_contracts::NodeId>,
        request: &ApprovalRequest,
        own_server: bool,
        has_project: bool,
        now: DateTimeUtc,
        driver: &vanish_contracts::ProviderDriverKind,
    ) -> Option<Records> {
        let item = request.item_id.as_deref().unwrap_or(&request.request_id);
        let turn = self.turns.get_mut(turn_id)?;
        let session_id = turn.input.provider_thread.provider_session_id.clone()?;
        let ordinal = turn
            .positions
            .get(&format!("{item}:approval:{}", request.request_id), now)
            .ordinal;
        let scope = &turn.scope;
        let request_id =
            RuntimeRequestId::new(self.shared.env.ids.allocate(IdRequest::RuntimeRequest {
                driver,
                provider_turn_id: Some(&scope.provider_turn_id),
                native_request_id: Some(&request.request_id),
            }))
            .ok()?;
        let node_id = ids::approval_node(&request_id);
        let native = Some(strong_ref(driver, item));
        let mut node = scope.node(
            node_id.clone(),
            NodeKind::ApprovalRequest,
            Status::Waiting,
            native.clone(),
            now,
            now,
        );
        node.parent_node_id =
            Some(subagent_node.unwrap_or_else(|| ids::node_from_provider_item(driver, item)));
        node.runtime_request_id = Some(request_id.clone());
        let record: OrchestrationV2RuntimeRequest = read(json!({
            "id": request_id,
            "nodeId": node_id,
            "providerTurnId": scope.provider_turn_id,
            "nativeRequestRef": {
                "driver": driver,
                "nativeId": request.request_id,
                "strength": OrchestrationV2NativeRefStrength::Strong,
            },
            "kind": request_kind(request.kind),
            "status": "pending",
            "responseCapability": { "type": "live", "providerSessionId": session_id },
            "createdAt": now,
            "resolvedAt": null,
        }))?;
        // Only confirmations have their own buttons; the others have the usual ones.
        let options = (request.kind == ApprovalKind::McpElicitation).then(|| {
            request
                .options
                .iter()
                .filter_map(|option| {
                    let mut value = json!({
                        "decision": option.decision,
                        "label": option.label,
                    });
                    if option.decision == Decision::AcceptAlways && own_server {
                        if !has_project {
                            return None;
                        }
                        value["label"] = json!("Always allow in this project");
                        value["scope"] = json!("project");
                    }
                    read(value)
                })
                .collect::<Vec<_>>()
        });
        let reason = request
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(str::to_owned);
        let request_kind = read(json!(request_kind(request.kind)))?;
        let app_name = request.app_name.clone();
        let base = ItemBase {
            parent_item_id: None,
            title: None,
            ..scope.base(
                ids::approval_turn_item(&request_id),
                Some(node_id),
                native,
                crate::sessions::bridge::Position {
                    ordinal,
                    started_at: now,
                },
                Status::Waiting,
                now,
            )
        };
        let item = turn_item!(
            base,
            ApprovalRequest(OrchestrationV2TurnItemApprovalRequest) {
                request_id: request_id.clone(),
                request_kind: request_kind,
                prompt: request.prompt.clone(),
                reason: reason,
                full_access_override: None,
                app_name: app_name,
                push_hooks: None,
                options: options,
            }
        );
        Some(Records {
            updates: [
                scope.node_update(node),
                scope.item_update(item),
                Update::RuntimeRequestUpdated {
                    driver: driver.clone(),
                    thread_id: Some(scope.thread_id.clone()),
                    runtime_request: Box::new(record),
                },
            ],
            request_id,
        })
    }

    /// The records of questions. `live` ones are answered to Codex, the others by a message.
    fn question_records(
        &mut self,
        turn_id: &str,
        item_id: &str,
        native_request_id: &str,
        questions: Value,
        live: bool,
    ) -> Option<Records> {
        let now = self.now();
        let driver = self.shared.driver.clone();
        let turn = self.turns.get_mut(turn_id)?;
        let capability = if live {
            let session_id = turn.input.provider_thread.provider_session_id.clone()?;
            json!({ "type": "live", "providerSessionId": session_id })
        } else {
            json!({ "type": "message" })
        };
        let position = turn.positions.get(item_id, now);
        let scope = &turn.scope;
        let request_id =
            RuntimeRequestId::new(self.shared.env.ids.allocate(IdRequest::RuntimeRequest {
                driver: &driver,
                provider_turn_id: Some(&scope.provider_turn_id),
                native_request_id: Some(native_request_id),
            }))
            .ok()?;
        let node_id = ids::node_from_provider_item(&driver, item_id);
        let native = Some(strong_ref(&driver, item_id));
        let mut node = scope.node(
            node_id.clone(),
            NodeKind::UserInputRequest,
            Status::Waiting,
            native.clone(),
            now,
            now,
        );
        node.runtime_request_id = Some(request_id.clone());
        let record: OrchestrationV2RuntimeRequest = read(json!({
            "id": request_id,
            "nodeId": node_id,
            "providerTurnId": scope.provider_turn_id,
            "nativeRequestRef": {
                "driver": driver,
                "nativeId": native_request_id,
                "strength": OrchestrationV2NativeRefStrength::Strong,
            },
            "kind": "user_input",
            "status": "pending",
            "responseCapability": capability,
            "createdAt": now,
            "resolvedAt": null,
        }))?;
        let questions = read(questions)?;
        let response_mode = (!live).then_some(vanish_contracts::lit::Message);
        let base = scope.base(
            ids::turn_item_from_provider_item(&driver, item_id),
            Some(node_id),
            native,
            crate::sessions::bridge::Position {
                ordinal: position.ordinal,
                started_at: now,
            },
            Status::Waiting,
            now,
        );
        let item = turn_item!(
            base,
            UserInputRequest(OrchestrationV2TurnItemUserInputRequest) {
                request_id: request_id.clone(),
                questions: questions,
                question_answer: None,
                answered_by: None,
                response_mode: response_mode,
            }
        );
        Some(Records {
            updates: [
                scope.node_update(node),
                scope.item_update(item),
                Update::RuntimeRequestUpdated {
                    driver: driver.clone(),
                    thread_id: Some(scope.thread_id.clone()),
                    runtime_request: Box::new(record),
                },
            ],
            request_id,
        })
    }

    pub(super) fn questions_asked(
        &mut self,
        thread_id: Option<&str>,
        turn_id: Option<&str>,
        request: QuestionRequest,
    ) {
        let native = request.request_id.clone();
        let Some(turn_id) = self.request_turn(thread_id, turn_id) else {
            self.empty_answers(native);
            return;
        };
        let item = request.item_id.as_deref().unwrap_or(&native).to_owned();
        let questions: Vec<Value> = request
            .questions
            .iter()
            .map(|question| {
                let options: Vec<Value> = question
                    .options
                    .iter()
                    .map(|o| json!({ "label": o.label, "description": o.description }))
                    .collect();
                json!({
                    "id": question.id,
                    "header": question.header,
                    "question": question.question,
                    "options": options,
                })
            })
            .collect();
        let Some(records) = self.question_records(&turn_id, &item, &native, questions.into(), true)
        else {
            self.empty_answers(native);
            return;
        };
        let Some(token) = self.turns.get(&turn_id).map(|turn| turn.session) else {
            return;
        };
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        session.requests.pending.insert(
            records.request_id,
            Pending {
                native,
                turn_id,
                kind: PendingKind::Questions,
            },
        );
        self.emit_all(token, records.updates);
    }

    fn empty_answers(&mut self, native: String) {
        let codex = self.codex.clone();
        self.spawn(async move {
            if let Err(error) = codex.answer_questions(&native, BTreeMap::new()).await {
                tracing::warn!(%error, "could not answer Codex questions");
            }
            Box::new(|_: &mut State| {}) as super::state::Job
        });
    }

    /// Questions in an asynchronous message: the user answers with their next message.
    pub(super) fn ask_by_message(&mut self, turn_id: &str, item_id: &str, item: &Value) {
        let questions: Vec<Value> = item["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, question)| {
                let options: Vec<Value> = question["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    // A label without a description describes itself.
                    .map(|label| json!({ "label": label, "description": label }))
                    .collect();
                json!({
                    "id": index.to_string(),
                    "header": "Question",
                    "question": str_of(question, "title").unwrap_or_default(),
                    "options": options,
                })
            })
            .collect();
        let native = format!("async:{item_id}");
        let Some(records) =
            self.question_records(turn_id, item_id, &native, questions.into(), false)
        else {
            return;
        };
        if let Some(token) = self.turns.get(turn_id).map(|turn| turn.session) {
            self.emit_all(token, records.updates);
        }
    }

    /// Codex no longer waits for the request.
    pub(super) fn request_resolved(&mut self, native: &str) {
        for session in self.sessions.values_mut() {
            session
                .requests
                .pending
                .retain(|_, pending| pending.native != native);
        }
        for turn in self.turns.values_mut() {
            if let Some(awaited) = &mut turn.work.awaited {
                awaited.quiet_since = Some(Instant::now());
            }
        }
    }

    /// Takes a pending request and turns the user's answer into Codex's.
    pub(super) fn take_reply(
        &mut self,
        token: u64,
        answer: RequestAnswer,
    ) -> Result<Reply, ProviderError> {
        let request_id = answer.request_id;
        let fail = |cause: String| {
            let mut error = ProviderError::new(
                ProviderErrorKind::RuntimeRequestResponse,
                format!(
                    "Failed to respond to codex runtime request {}.",
                    request_id.as_str()
                ),
            );
            error.cause = Some(cause);
            error
        };
        let id = request_id.as_str();
        let Some(session) = self.sessions.get_mut(&token) else {
            return Err(fail(format!("No pending Codex runtime request {id}.")));
        };
        let Some(pending) = session.requests.pending.get(&request_id) else {
            return Err(fail(format!("No pending Codex runtime request {id}.")));
        };
        let reply = match &pending.kind {
            PendingKind::Questions => {
                let Some(answers) = answer.answers else {
                    return Err(fail(format!(
                        "Codex user input request {id} requires answers."
                    )));
                };
                Reply {
                    native: pending.native.clone(),
                    answer: Answer::Questions(answers.into_iter().collect()),
                    remember: None,
                }
            }
            PendingKind::Approval {
                kind,
                own_server,
                project,
            } => {
                let Some(given) = answer.decision else {
                    return Err(fail(format!(
                        "Codex {kind} request {id} requires an approval decision."
                    )));
                };
                let always = given == ProviderApprovalDecision::AcceptAlways;
                // Vanish checks its own grant on every call, so Codex is told only "accept".
                let sent = if always && *own_server {
                    Decision::Accept
                } else {
                    decision(given)
                };
                Reply {
                    native: pending.native.clone(),
                    answer: Answer::Decision(sent),
                    remember: project
                        .clone()
                        .filter(|_| always)
                        .map(|project| (project, pending.turn_id.clone())),
                }
            }
        };
        session.requests.pending.remove(&request_id);
        Ok(reply)
    }

    pub(super) fn approval_not_saved(
        &mut self,
        turn_id: &str,
        request_id: &str,
        approval: &CodexMcpToolApproval,
    ) {
        let now = self.now();
        let driver = self.shared.driver.clone();
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        let native = format!("mcp-approval-save-failed:{request_id}");
        let position = turn.positions.get(&native, now);
        let mut base = turn.scope.base(
            ids::turn_item_from_provider_item(&driver, &native),
            Some(turn.node_id.clone()),
            Some(weak_ref(&driver, &native)),
            position,
            Status::Completed,
            position.started_at,
        );
        base.title = Some("Tool approval not saved".to_owned());
        let message = format!(
            "Approved {} for this call only. Vanish couldn't save the project approval and \
             will ask again next time.",
            approval.tool
        );
        let item = turn_item!(
            base,
            SystemNotice(OrchestrationV2TurnItemSystemNotice) {
                message: message,
                level: read(json!("warning")),
                mcp_sign_in: None,
            }
        );
        let token = turn.session;
        let update = turn.scope.item_update(item);
        self.emit(token, update);
    }
}
