//! What the program waits for: approvals, questions, MCP elicitations and the dialog about a
//! long-idle conversation, each as a runtime request with its node and turn item. The program's
//! request stays open until the answer, or until the program withdraws it.

use std::collections::HashSet;

use indexmap::IndexMap;
use serde_json::{Value, json};
use vanish_claude::Decision;
use vanish_claude::event::{PermissionRequest, Question, RequestKind};
use vanish_contracts::{
    DateTimeUtc, NodeId, OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeKind,
    OrchestrationV2PendingRuntimeRequestSummaryKind, OrchestrationV2RuntimeRequest,
    OrchestrationV2RuntimeRequestStatus, OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus,
    OrchestrationV2UserInputQuestion, OrchestrationV2UserInputQuestionOptionsItem,
    ProviderApprovalDecision, ProviderApprovalFullAccessOverride, ProviderApprovalOption,
    ProviderRequestKind, ProviderSessionId, RuntimeRequestId,
};

use super::turn::Turn;
use crate::ids;
use crate::model::{IdRequest, IdSource, ProviderError, ProviderErrorKind, RequestAnswer, Update};
use crate::sessions::bridge::{ItemBase, strong_ref, turn_item};

const RESUME_COMPACT: &str = "Compact and continue";
const RESUME_KEEP: &str = "Keep full history";
const RESUME_NEVER: &str = "Don't ask again";

/// What goes back to the program.
#[derive(Debug)]
pub(super) enum Reply {
    Permission(u64, Decision),
    Question(u64, Vec<(String, Vec<String>)>),
    /// A result object as the SDK's callback returns it.
    Raw(u64, Value),
}

#[derive(Debug)]
enum Waiting {
    Approval {
        can_allow_for_session: bool,
    },
    /// The questions as the program wrote them, keyed by the trimmed id the app answers.
    Questions(IndexMap<String, String>),
    Elicitation {
        acceptance: Value,
        /// Remembered when the user allows it for the session.
        grant: Option<String>,
    },
    Resume(String),
}

struct Pending {
    program_id: u64,
    waiting: Waiting,
    request: OrchestrationV2RuntimeRequest,
    node: OrchestrationV2ExecutionNode,
    item: OrchestrationV2TurnItem,
}

/// What a request's records take from the turn it is asked in.
pub(super) struct Asking<'a> {
    pub turn: &'a mut Turn,
    pub ids: &'a dyn IdSource,
    pub session_id: &'a ProviderSessionId,
    /// The node and title of the subagent that asks.
    pub subagent: Option<(NodeId, Option<String>)>,
}

struct Card {
    native_item: String,
    native_request: String,
    parent: Option<NodeId>,
    kind: OrchestrationV2PendingRuntimeRequestSummaryKind,
}

enum CardBody {
    Approval {
        kind: ProviderRequestKind,
        prompt: Option<String>,
        app_name: Option<String>,
        reason: Option<String>,
        full_access_override: Option<ProviderApprovalFullAccessOverride>,
        options: Option<Vec<ProviderApprovalOption>>,
    },
    Questions(Vec<OrchestrationV2UserInputQuestion>),
}

#[derive(Default)]
pub(super) struct Requests {
    pending: IndexMap<RuntimeRequestId, Pending>,
    /// MCP server and message of elicitations allowed for the session.
    grants: HashSet<String>,
}

fn option(decision: ProviderApprovalDecision, label: &str) -> ProviderApprovalOption {
    ProviderApprovalOption {
        decision,
        label: label.to_owned(),
        warning: None,
        scope: None,
    }
}

/// Text without the terminal escapes of the program's own prompt renderer.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        // CSI runs to its final letter; any other escape is one character.
        if chars.next() == Some('[') {
            chars.by_ref().find(|c| ('\u{40}'..='\u{7e}').contains(c));
        }
    }
    out.trim().to_owned()
}

/// Claude Code's removal safety check denies in bypass mode what it cannot ask about.
pub(super) fn removal_denial(request: &PermissionRequest) -> Option<String> {
    if request.tool != "Bash" || request.matched_ask_rule {
        return None;
    }
    let reason = plain(request.reason.as_deref().unwrap_or_default());
    let lower = reason.to_ascii_lowercase();
    let dangerous = lower.starts_with("dangerous rm ")
        || lower.starts_with("dangerous rmdir ")
        || lower.contains("dangerous removal")
        || reason == "This shell -c script runs rm and could not be checked"
        || reason == "A permission rule denies a command in this shell -c script";
    dangerous.then(|| format!("Claude Code's removal safety check denied this command; the user did not reject it. The command did not run. Do not bypass the check by splitting the removal, putting it in a script, or using another tool or shell. If the warning below supplies a safe rewrite, use it and let the same check evaluate it. Otherwise continue the rest of the task without the removal and tell the user what you needed to delete and why. Warning: {reason}"))
}

fn app_questions(
    questions: &[Question],
) -> (
    Vec<OrchestrationV2UserInputQuestion>,
    IndexMap<String, String>,
) {
    let mut out = Vec::new();
    let mut originals = IndexMap::new();
    for (index, question) in questions.iter().enumerate() {
        let text = question.question.trim();
        if text.is_empty() {
            continue;
        }
        let header = question.header.trim();
        originals.insert(text.to_owned(), question.question.clone());
        out.push(OrchestrationV2UserInputQuestion {
            id: text.to_owned(),
            header: if header.is_empty() {
                format!("Question {}", index + 1)
            } else {
                header.to_owned()
            },
            question: text.to_owned(),
            options: question
                .options
                .iter()
                .filter(|o| !o.label.trim().is_empty())
                .map(|o| {
                    let label = o.label.trim().to_owned();
                    let description = o.description.trim();
                    OrchestrationV2UserInputQuestionOptionsItem {
                        description: if description.is_empty() {
                            label.clone()
                        } else {
                            description.to_owned()
                        },
                        label,
                        value: None,
                        preview: o.preview.clone(),
                    }
                })
                .collect(),
            multi_select: Some(question.multi_select),
            min_selections: None,
            allow_custom_answer: None,
            initial_answer: None,
            required: None,
        });
    }
    (out, originals)
}

/// The values of a form that only confirm: the first choice that allows once. `None` when the
/// form asks for more than a confirmation.
fn acceptance(payload: &Value) -> Option<Value> {
    if payload["mode"] == "url" {
        return None;
    }
    let schema = payload["requestedSchema"].as_object()?;
    let mut content = serde_json::Map::new();
    for (key, field) in schema
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let chosen = choices(field)
            .into_iter()
            .find(|value| once(value) && persistence(value).is_none());
        if let Some(value) = chosen {
            content.insert(key.clone(), json!(value));
        } else if field["type"] == "boolean" && persistence(key).is_some() {
            content.insert(key.clone(), json!(false));
        }
    }
    let missing = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|key| !content.contains_key(key));
    (!missing).then(|| json!({ "action": "accept", "content": content }))
}

fn choices(field: &Value) -> Vec<&str> {
    if let Some(options) = field["oneOf"].as_array() {
        return options.iter().filter_map(|o| o["const"].as_str()).collect();
    }
    field["enum"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn once(choice: &str) -> bool {
    let words: String = choice
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '_' | '-'))
        .collect();
    ["once", "accept", "approve", "allow"].iter().any(|verb| {
        words
            .strip_prefix(verb)
            .is_some_and(|rest| matches!(rest, "" | "once" | "onceonly" | "thistime"))
    })
}

fn persistence(value: &str) -> Option<&'static str> {
    let value = value.to_lowercase();
    if value.contains("session") {
        return Some("session");
    }
    ["always", "permanent", "forever", "persistent"]
        .iter()
        .any(|word| value.contains(word))
        .then_some("always")
}

fn offers_session(payload: &Value) -> bool {
    payload["mode"] != "url"
        && payload["requestedSchema"]["properties"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(_, field)| {
                choices(field)
                    .into_iter()
                    .any(|value| persistence(value) == Some("session"))
            })
}

fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl Requests {
    #[allow(clippy::too_many_arguments, reason = "each is one part of the request")]
    fn open(
        &mut self,
        asking: Asking<'_>,
        program_id: u64,
        card: Card,
        body: CardBody,
        waiting: Waiting,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) -> Result<(), vanish_contracts::check::Invalid> {
        let Asking {
            turn,
            ids: source,
            session_id,
            subagent,
        } = asking;
        let driver = turn.scope.driver.clone();
        let request_id = RuntimeRequestId::new(source.allocate(IdRequest::RuntimeRequest {
            driver: &driver,
            provider_turn_id: Some(&turn.scope.provider_turn_id),
            native_request_id: Some(&card.native_request),
        }))?;
        let node_id = ids::approval_node(&request_id);
        // A subagent's request belongs to no run of its own.
        let (run_id, turn_id) = if subagent.is_some() {
            (None, None)
        } else {
            (
                turn.scope.run_id.clone(),
                Some(turn.scope.provider_turn_id.clone()),
            )
        };
        let position = turn.positions.get(
            &format!("{}:approval:{}", card.native_item, card.native_request),
            now,
        );
        let native = strong_ref(&driver, &card.native_request);
        let asks_questions = matches!(body, CardBody::Questions(_));
        let parent = card
            .parent
            .or_else(|| subagent.as_ref().map(|(node, _)| node.clone()))
            .unwrap_or_else(|| ids::node_from_provider_item(&driver, &card.native_item));
        let node = OrchestrationV2ExecutionNode {
            id: node_id.clone(),
            thread_id: turn.scope.thread_id.clone(),
            run_id: run_id.clone(),
            parent_node_id: Some(parent),
            root_node_id: turn.scope.root_node_id.clone(),
            kind: if asks_questions {
                OrchestrationV2ExecutionNodeKind::UserInputRequest
            } else {
                OrchestrationV2ExecutionNodeKind::ApprovalRequest
            },
            status: vanish_contracts::OrchestrationV2ExecutionNodeStatus::Waiting,
            counts_for_run: false,
            provider_thread_id: Some(turn.scope.provider_thread_id.clone()),
            provider_turn_id: turn_id.clone(),
            native_item_ref: Some(native.clone()),
            runtime_request_id: Some(request_id.clone()),
            checkpoint_scope_id: None,
            started_at: Some(now),
            completed_at: None,
        };
        let feedback = !asks_questions
            && card.kind != OrchestrationV2PendingRuntimeRequestSummaryKind::McpElicitation;
        let mut capability = json!({ "type": "live", "providerSessionId": session_id });
        if feedback {
            capability["supportsFeedback"] = json!(true);
        }
        let request = OrchestrationV2RuntimeRequest {
            id: request_id.clone(),
            node_id: node_id.clone(),
            provider_turn_id: turn_id.clone(),
            native_request_ref: Some(native.clone()),
            kind: card.kind,
            status: OrchestrationV2RuntimeRequestStatus::Pending,
            response_capability: serde_json::from_value(capability)
                .map_err(|_| vanish_contracts::check::Invalid("response capability".into()))?,
            created_at: now,
            resolved_at: None,
            decision: None,
            feedback: None,
            answers: None,
        };
        let base = ItemBase {
            id: ids::approval_turn_item(&request_id),
            thread_id: turn.scope.thread_id.clone(),
            run_id,
            node_id: Some(node_id),
            provider_thread_id: Some(turn.scope.provider_thread_id.clone()),
            provider_turn_id: turn_id,
            native_item_ref: Some(native),
            parent_item_id: None,
            ordinal: position.ordinal,
            status: OrchestrationV2TurnItemStatus::Waiting,
            title: None,
            started_at: Some(now),
            completed_at: None,
            updated_at: now,
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
        };
        let item = match body {
            CardBody::Questions(questions) => {
                turn_item!(base, UserInputRequest(OrchestrationV2TurnItemUserInputRequest) {
                    request_id: request_id.clone(),
                    questions: questions,
                    question_answer: None,
                    answered_by: None,
                    response_mode: None,
                })
            }
            CardBody::Approval {
                kind,
                prompt,
                app_name,
                reason,
                full_access_override,
                options,
            } => turn_item!(base, ApprovalRequest(OrchestrationV2TurnItemApprovalRequest) {
                request_id: request_id.clone(),
                request_kind: kind,
                prompt: prompt,
                reason: reason,
                full_access_override: full_access_override,
                app_name: app_name,
                push_hooks: None,
                options: options,
            }),
        };
        out.push(Update::NodeUpdated {
            driver: driver.clone(),
            node: Box::new(node.clone()),
        });
        out.push(Update::RuntimeRequestUpdated {
            driver: driver.clone(),
            thread_id: request
                .provider_turn_id
                .is_none()
                .then(|| node.thread_id.clone()),
            runtime_request: Box::new(request.clone()),
        });
        out.push(turn.scope.item_update(item.clone()));
        self.pending.insert(
            request_id,
            Pending {
                program_id,
                waiting,
                request,
                node,
                item,
            },
        );
        Ok(())
    }

    pub(super) fn permission(
        &mut self,
        asking: Asking<'_>,
        request: &PermissionRequest,
        bypass: bool,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) -> Result<(), vanish_contracts::check::Invalid> {
        let (kind, summary) = match request.kind {
            RequestKind::Command => (
                ProviderRequestKind::Command,
                OrchestrationV2PendingRuntimeRequestSummaryKind::Command,
            ),
            RequestKind::FileRead => (
                ProviderRequestKind::FileRead,
                OrchestrationV2PendingRuntimeRequestSummaryKind::FileRead,
            ),
            RequestKind::FileChange => (
                ProviderRequestKind::FileChange,
                OrchestrationV2PendingRuntimeRequestSummaryKind::FileChange,
            ),
        };
        let reason = plain(request.reason.as_deref().unwrap_or_default());
        let full_access_override = bypass.then_some(if request.matched_ask_rule {
            ProviderApprovalFullAccessOverride::AskRule
        } else {
            ProviderApprovalFullAccessOverride::ProviderCheck
        });
        let card = Card {
            native_item: request.tool_id.clone(),
            native_request: request.tool_id.clone(),
            parent: None,
            kind: summary,
        };
        let body = CardBody::Approval {
            kind,
            prompt: Some(request.prompt.clone()),
            app_name: asking
                .subagent
                .as_ref()
                .and_then(|(_, title)| title.clone()),
            reason: Some(reason).filter(|r| !r.is_empty() && *r != request.prompt),
            full_access_override,
            options: (!request.can_allow_for_session).then(|| {
                vec![
                    option(ProviderApprovalDecision::Decline, "Decline"),
                    option(ProviderApprovalDecision::Accept, "Approve"),
                ]
            }),
        };
        let waiting = Waiting::Approval {
            can_allow_for_session: request.can_allow_for_session,
        };
        self.open(asking, request.id, card, body, waiting, now, out)
    }

    pub(super) fn question(
        &mut self,
        asking: Asking<'_>,
        id: u64,
        tool_id: &str,
        questions: &[Question],
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) -> Result<(), vanish_contracts::check::Invalid> {
        let (questions, originals) = app_questions(questions);
        let card = Card {
            native_item: tool_id.to_owned(),
            native_request: tool_id.to_owned(),
            parent: None,
            kind: OrchestrationV2PendingRuntimeRequestSummaryKind::UserInput,
        };
        self.open(
            asking,
            id,
            card,
            CardBody::Questions(questions),
            Waiting::Questions(originals),
            now,
            out,
        )
    }

    /// An MCP server asks to confirm something. A request the card cannot answer is cancelled.
    pub(super) fn elicitation(
        &mut self,
        asking: Asking<'_>,
        id: u64,
        payload: &Value,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) -> Result<Option<Reply>, vanish_contracts::check::Invalid> {
        let Some(acceptance) = acceptance(payload) else {
            tracing::warn!("cancelled an MCP elicitation the approval card cannot answer");
            return Ok(Some(Reply::Raw(id, json!({ "action": "cancel" }))));
        };
        let server = payload["serverName"].as_str().unwrap_or_default();
        let message = payload["message"].as_str().unwrap_or_default();
        let grant = offers_session(payload).then(|| format!("{server}\u{0}{message}"));
        if grant.as_ref().is_some_and(|g| self.grants.contains(g)) {
            return Ok(Some(Reply::Raw(id, acceptance)));
        }
        let app_name = [
            &payload["displayName"],
            &payload["title"],
            &payload["serverName"],
        ]
        .into_iter()
        .find_map(Value::as_str)
        .map(str::to_owned);
        let native = format!("mcp-elicitation:{id}");
        let card = Card {
            native_item: native.clone(),
            native_request: native,
            parent: None,
            kind: OrchestrationV2PendingRuntimeRequestSummaryKind::McpElicitation,
        };
        let mut options = vec![
            option(ProviderApprovalDecision::Cancel, "Cancel"),
            option(ProviderApprovalDecision::Decline, "Decline"),
            option(ProviderApprovalDecision::Accept, "Approve"),
        ];
        if grant.is_some() {
            options.insert(
                2,
                option(
                    ProviderApprovalDecision::AcceptForSession,
                    "Always allow this session",
                ),
            );
        }
        let body = CardBody::Approval {
            kind: ProviderRequestKind::McpElicitation,
            prompt: Some(message.to_owned()),
            app_name,
            reason: None,
            full_access_override: None,
            options: Some(options),
        };
        self.open(
            asking,
            id,
            card,
            body,
            Waiting::Elicitation { acceptance, grant },
            now,
            out,
        )?;
        Ok(None)
    }

    /// Claude Code asks whether to compact a long-idle conversation before going on with it.
    pub(super) fn resume_dialog(
        &mut self,
        asking: Asking<'_>,
        id: u64,
        payload: &Value,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) -> Result<(), vanish_contracts::check::Invalid> {
        let number = |key: &str| payload["payload"][key].as_u64().unwrap_or_default();
        let age = number("sessionAgeMinutes");
        let age = if age >= 60 {
            format!("{}h {}m", age / 60, age % 60)
        } else {
            format!("{age}m")
        };
        let question = format!(
            "This session is {age} old and uses {} tokens. Compact it before continuing?",
            thousands(number("estimatedTokens"))
        );
        let choice = |label: &str, description: &str| OrchestrationV2UserInputQuestionOptionsItem {
            label: label.to_owned(),
            description: description.to_owned(),
            value: None,
            preview: None,
        };
        let questions = vec![OrchestrationV2UserInputQuestion {
            id: question.clone(),
            header: "Resume session".to_owned(),
            question: question.clone(),
            options: vec![
                choice(
                    RESUME_COMPACT,
                    "Resume with a summary and use fewer tokens.",
                ),
                choice(RESUME_KEEP, "Resume without changing the conversation."),
                choice(
                    RESUME_NEVER,
                    "Keep full history and skip future resume prompts.",
                ),
            ],
            multi_select: Some(false),
            min_selections: None,
            allow_custom_answer: None,
            initial_answer: None,
            required: None,
        }];
        let native = payload["toolUseID"]
            .as_str()
            .map_or_else(|| format!("resume-return:{id}"), str::to_owned);
        let card = Card {
            native_item: native.clone(),
            native_request: native,
            parent: Some(asking.turn.scope.root_node_id.clone()),
            kind: OrchestrationV2PendingRuntimeRequestSummaryKind::UserInput,
        };
        self.open(
            asking,
            id,
            card,
            CardBody::Questions(questions),
            Waiting::Resume(question),
            now,
            out,
        )
    }

    /// The reply to the program for the user's answer. The request stays open when the answer
    /// cannot be given.
    pub(super) fn answer(&mut self, answer: &RequestAnswer) -> Result<Reply, ProviderError> {
        let refuse = |message: String| {
            ProviderError::new(ProviderErrorKind::RuntimeRequestResponse, message)
        };
        let Some(pending) = self.pending.get(&answer.request_id) else {
            return Err(refuse(format!(
                "No pending Claude runtime request {}.",
                answer.request_id
            )));
        };
        let id = pending.program_id;
        let text = |value: &Value| match value {
            Value::String(text) => vec![text.clone()],
            Value::Array(list) => list
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
            Value::Null => vec![String::new()],
            other => vec![other.to_string()],
        };
        let reply = match (&pending.waiting, answer.decision, &answer.answers) {
            (Waiting::Questions(originals), _, Some(answers)) => Reply::Question(
                id,
                answers
                    .iter()
                    .map(|(key, value)| {
                        let question = originals.get(key).unwrap_or(key);
                        (question.clone(), text(value))
                    })
                    .collect(),
            ),
            (Waiting::Resume(question), _, Some(answers)) => {
                let chosen = answers.get(question).map(text).unwrap_or_default();
                let result = match chosen.first().map(String::as_str) {
                    Some(RESUME_COMPACT) => "compact",
                    Some(RESUME_NEVER) => "never",
                    _ => "continue",
                };
                Reply::Raw(id, json!({ "behavior": "completed", "result": result }))
            }
            (
                Waiting::Approval {
                    can_allow_for_session,
                },
                Some(decision),
                _,
            ) => Reply::Permission(
                id,
                match decision {
                    ProviderApprovalDecision::Accept => Decision::Allow,
                    ProviderApprovalDecision::AcceptForSession if *can_allow_for_session => {
                        Decision::AllowForSession
                    }
                    ProviderApprovalDecision::Decline => Decision::Deny {
                        feedback: answer.feedback.clone(),
                    },
                    ProviderApprovalDecision::Cancel => Decision::Cancel,
                    _ => return Err(refuse("Claude does not offer this choice.".to_owned())),
                },
            ),
            (Waiting::Elicitation { acceptance, grant }, Some(decision), _) => {
                let value = match decision {
                    ProviderApprovalDecision::Accept => acceptance.clone(),
                    ProviderApprovalDecision::AcceptForSession if grant.is_some() => {
                        self.grants.extend(grant.clone());
                        acceptance.clone()
                    }
                    ProviderApprovalDecision::Decline => json!({ "action": "decline" }),
                    ProviderApprovalDecision::Cancel => json!({ "action": "cancel" }),
                    _ => return Err(refuse("Claude does not offer this choice.".to_owned())),
                };
                Reply::Raw(id, value)
            }
            _ => {
                return Err(refuse(format!(
                    "Claude runtime request {} needs a different answer.",
                    answer.request_id
                )));
            }
        };
        self.pending.shift_remove(&answer.request_id);
        Ok(reply)
    }

    /// The program withdrew a request, or its turn or process is over.
    pub(super) fn cancel(
        &mut self,
        program_id: Option<u64>,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        let gone: Vec<RuntimeRequestId> = self
            .pending
            .iter()
            .filter(|(_, p)| program_id.is_none_or(|id| p.program_id == id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            let Some(mut pending) = self.pending.shift_remove(&id) else {
                continue;
            };
            let Some(driver) = pending
                .node
                .native_item_ref
                .as_ref()
                .map(|r| r.driver.clone())
            else {
                continue;
            };
            pending.node.status = vanish_contracts::OrchestrationV2ExecutionNodeStatus::Cancelled;
            pending.node.completed_at = Some(now);
            pending.request.status = OrchestrationV2RuntimeRequestStatus::Cancelled;
            pending.request.resolved_at = Some(now);
            match &mut pending.item {
                OrchestrationV2TurnItem::ApprovalRequest(item) => {
                    item.status = OrchestrationV2TurnItemStatus::Cancelled;
                    item.completed_at = Some(now);
                    item.updated_at = now;
                }
                OrchestrationV2TurnItem::UserInputRequest(item) => {
                    item.status = OrchestrationV2TurnItemStatus::Cancelled;
                    item.completed_at = Some(now);
                    item.updated_at = now;
                }
                _ => {}
            }
            let thread_id = pending
                .request
                .provider_turn_id
                .is_none()
                .then(|| pending.node.thread_id.clone());
            out.push(Update::NodeUpdated {
                driver: driver.clone(),
                node: Box::new(pending.node),
            });
            out.push(crate::sessions::bridge::item_update(&driver, pending.item));
            out.push(Update::RuntimeRequestUpdated {
                driver,
                thread_id,
                runtime_request: Box::new(pending.request),
            });
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_confirming_form_is_accepted() {
        let form = json!({ "mode": "form", "requestedSchema": {
            "type": "object",
            "properties": { "choice": { "type": "string", "enum": ["always", "allow_once"] } },
            "required": ["choice"],
        }});
        assert_eq!(
            acceptance(&form),
            Some(json!({ "action": "accept", "content": { "choice": "allow_once" } }))
        );
        assert_eq!(
            acceptance(&json!({ "requestedSchema": {
                "properties": { "name": { "type": "string" } }, "required": ["name"] } })),
            None
        );
        assert_eq!(acceptance(&json!({ "mode": "url" })), None);
    }

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(42), "42");
    }
}
