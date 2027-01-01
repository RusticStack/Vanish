//! What the agent waits for the user to answer: approvals and questions.

use serde_json::{Value, json};
use vanish_acp::{Form, Question, answered_option, approval_options, option_of_kind};
use vanish_contracts::{
    DateTimeUtc, NodeId, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeKind as NodeKind, OrchestrationV2RuntimeRequest,
    OrchestrationV2RuntimeRequestStatus, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as Status, ProviderApprovalDecision, RuntimeRequestId,
    TurnItemId,
};

use super::records::{Records, read};
use crate::ids;
use crate::model::{IdRequest, IdSource, RequestAnswer, Update};
use crate::sessions::bridge::{ItemBase, Position, node_status, turn_item};

/// The answer to a permission request nobody can decide.
pub(super) fn cancelled() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}

/// The answer that chooses the first option of one of `kinds`.
pub(super) fn selected(params: &Value, kinds: &[&str]) -> Value {
    match kinds.iter().find_map(|kind| option_of_kind(params, kind)) {
        Some(option) => json!({"outcome": {
            "outcome": "selected",
            "optionId": option["optionId"],
        }}),
        None => cancelled(),
    }
}

/// What the agent asked.
pub(super) enum Asked {
    Approval {
        params: Value,
    },
    /// A question whose choices are the options of a permission request.
    Choice {
        params: Value,
        question: Question,
    },
    Form(Box<Form>),
    Grok(Box<vanish_acp::GrokQuestions>),
}

impl Asked {
    /// The answer when the turn ends without one from the user.
    fn dropped(&self) -> Value {
        match self {
            Self::Form(_) => json!({"action": "cancel"}),
            Self::Grok(_) => vanish_acp::GrokQuestions::cancelled(),
            _ => cancelled(),
        }
    }
}

/// A request that waits for the user.
pub(super) struct Pending {
    /// The JSON-RPC id to answer.
    pub rpc: Value,
    pub terminal: Option<Box<vanish_acp::TerminalCommand>>,
    asked: Asked,
    node: OrchestrationV2ExecutionNode,
    request: OrchestrationV2RuntimeRequest,
    item: OrchestrationV2TurnItem,
}

/// How the user's answer is told to the agent.
#[derive(Debug, thiserror::Error)]
pub(super) enum AnswerError {
    #[error("ACP approval request {0} requires a decision")]
    NoDecision(String),
}

impl Pending {
    pub(super) fn answer(&self, answer: &RequestAnswer) -> Result<Value, AnswerError> {
        let id = || answer.request_id.as_str().to_owned();
        let answers = || {
            answer.answers.as_ref().map(|values| {
                values
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect::<vanish_acp::Answers>()
            })
        };
        match &self.asked {
            Asked::Approval { params } => {
                let decision = answer
                    .decision
                    .ok_or_else(|| AnswerError::NoDecision(id()))?;
                Ok(match decision {
                    ProviderApprovalDecision::Accept => selected(params, &["allow_once"]),
                    // An agent may offer only one of the two; cancelling would stop an
                    // approved turn.
                    ProviderApprovalDecision::AcceptForSession
                    | ProviderApprovalDecision::AcceptAlways => {
                        selected(params, &["allow_always", "allow_once"])
                    }
                    ProviderApprovalDecision::Decline => selected(params, &["reject_once"]),
                    ProviderApprovalDecision::Cancel => cancelled(),
                })
            }
            Asked::Choice { params, question } => {
                let Some(answers) = &answer.answers else {
                    return Ok(cancelled());
                };
                let chosen = answers
                    .get(&question.id)
                    .and_then(|answer| answered_option(params, answer));
                Ok(match chosen {
                    Some(option) => {
                        json!({"outcome": {"outcome": "selected", "optionId": option}})
                    }
                    None => cancelled(),
                })
            }
            Asked::Form(form) => {
                Ok(answers().map_or_else(|| self.asked.dropped(), |given| form.respond(&given)))
            }
            Asked::Grok(questions) => {
                Ok(answers()
                    .map_or_else(|| self.asked.dropped(), |given| questions.respond(&given)))
            }
        }
    }

    /// Withdraws the request: the answer for the agent and what the timeline shows.
    pub(super) fn withdraw(mut self, records: &Records, now: DateTimeUtc) -> (Value, [Update; 3]) {
        let status = Status::Cancelled;
        self.request.status = OrchestrationV2RuntimeRequestStatus::Cancelled;
        self.request.resolved_at = Some(now);
        self.node.status = node_status(status);
        self.node.completed_at = Some(now);
        match &mut self.item {
            OrchestrationV2TurnItem::ApprovalRequest(item) => {
                item.status = status;
                item.completed_at = Some(now);
                item.updated_at = now;
            }
            OrchestrationV2TurnItem::UserInputRequest(item) => {
                item.status = status;
                item.completed_at = Some(now);
                item.updated_at = now;
            }
            _ => {}
        }
        let answer = self.asked.dropped();
        let updates = [
            request_update(records, self.request),
            records.scope.node_update(self.node),
            records.scope.item_update(self.item),
        ];
        (answer, updates)
    }
}

fn request_update(records: &Records, request: OrchestrationV2RuntimeRequest) -> Update {
    Update::RuntimeRequestUpdated {
        driver: records.scope.driver.clone(),
        thread_id: Some(records.scope.thread_id.clone()),
        runtime_request: Box::new(request),
    }
}

/// What the kind of a tool call asks permission for.
fn request_kind(tool_kind: &str) -> &'static str {
    match tool_kind {
        "read" | "search" | "fetch" => "file-read",
        "edit" | "delete" | "move" => "file-change",
        _ => "command",
    }
}

/// A request as it is kept, and what the timeline shows of it.
pub(super) type Shown = (RuntimeRequestId, Pending, [Update; 3]);

/// Where a request belongs and what it is called.
pub(super) struct Place<'a> {
    pub records: &'a Records,
    /// The provider session that can answer it.
    pub session_id: &'a vanish_contracts::ProviderSessionId,
    /// The call or question it is about.
    pub native_id: &'a str,
    /// What the agent calls the request.
    pub native_request_id: &'a str,
    /// Its place in the turn.
    pub ordinal: u64,
    pub ids: &'a dyn IdSource,
    pub now: DateTimeUtc,
}

impl Place<'_> {
    fn request_id(&self) -> Option<RuntimeRequestId> {
        let scope = &self.records.scope;
        RuntimeRequestId::new(self.ids.allocate(IdRequest::RuntimeRequest {
            driver: &scope.driver,
            provider_turn_id: Some(&scope.provider_turn_id),
            native_request_id: Some(self.native_request_id),
        }))
        .ok()
    }

    fn records(
        &self,
        id: &RuntimeRequestId,
        node_id: NodeId,
        item_id: TurnItemId,
        (node_kind, kind): (NodeKind, &str),
    ) -> Option<(
        OrchestrationV2ExecutionNode,
        OrchestrationV2RuntimeRequest,
        ItemBase,
    )> {
        let scope = &self.records.scope;
        let native = self.records.weak(self.native_id);
        let mut node = scope.node(
            node_id.clone(),
            node_kind,
            Status::Waiting,
            native.clone(),
            self.now,
            self.now,
        );
        node.runtime_request_id = Some(id.clone());
        let request = read(json!({
            "id": id,
            "nodeId": node_id,
            "providerTurnId": scope.provider_turn_id,
            "nativeRequestRef": self.records.weak(self.native_request_id),
            "kind": kind,
            "status": "pending",
            "responseCapability": { "type": "live", "providerSessionId": self.session_id },
            "createdAt": self.now,
            "resolvedAt": null,
        }))?;
        let base = scope.base(
            item_id,
            Some(node_id),
            native,
            Position {
                ordinal: self.ordinal,
                started_at: self.now,
            },
            Status::Waiting,
            self.now,
        );
        Some((node, request, base))
    }

    fn pending(
        &self,
        rpc: Value,
        asked: Asked,
        node: OrchestrationV2ExecutionNode,
        request: OrchestrationV2RuntimeRequest,
        item: OrchestrationV2TurnItem,
    ) -> Shown {
        let updates = [
            self.records.scope.node_update(node.clone()),
            request_update(self.records, request.clone()),
            self.records.scope.item_update(item.clone()),
        ];
        let pending = Pending {
            rpc,
            terminal: None,
            asked,
            node,
            request,
            item,
        };
        (pending.request.id.clone(), pending, updates)
    }

    /// An approval of a call of `tool_kind`.
    pub(super) fn approval(
        &self,
        rpc: Value,
        params: Value,
        tool_kind: &str,
        prompt: Option<String>,
    ) -> Option<Shown> {
        let id = self.request_id()?;
        let kind = request_kind(tool_kind);
        let (node, request, base) = self.records(
            &id,
            ids::approval_node(&id),
            ids::approval_turn_item(&id),
            (NodeKind::ApprovalRequest, kind),
        )?;
        let options = approval_options(&params)
            .iter()
            .filter_map(|option| read(json!(option)))
            .collect();
        let item = turn_item!(base, ApprovalRequest(OrchestrationV2TurnItemApprovalRequest) {
            request_id: id,
            request_kind: read(json!(kind))?,
            prompt: prompt,
            reason: None,
            full_access_override: None,
            app_name: None,
            push_hooks: None,
            options: Some(options),
        });
        Some(self.pending(rpc, Asked::Approval { params }, node, request, item))
    }

    /// Questions; `native_id` is the id they are stored under.
    pub(super) fn questions(&self, rpc: Value, asked: Asked) -> Option<Shown> {
        let questions = match &asked {
            Asked::Approval { .. } => return None,
            Asked::Choice { question, .. } => std::slice::from_ref(question),
            Asked::Form(form) => &form.questions,
            Asked::Grok(form) => &form.questions,
        };
        let questions: Vec<_> = questions.iter().filter_map(question).collect();
        let id = self.request_id()?;
        let (node, request, base) = self.records(
            &id,
            self.records.node_id(self.native_id),
            self.records.item_id(self.native_id),
            (NodeKind::UserInputRequest, "user_input"),
        )?;
        let item = turn_item!(base, UserInputRequest(OrchestrationV2TurnItemUserInputRequest) {
            request_id: id,
            questions: questions,
            question_answer: None,
            answered_by: None,
            response_mode: None,
        });
        Some(self.pending(rpc, asked, node, request, item))
    }
}

fn question(question: &Question) -> Option<vanish_contracts::OrchestrationV2UserInputQuestion> {
    let mut value = json!({
        "id": question.id,
        "header": question.header,
        "question": question.question,
        "options": question.options,
        "multiSelect": question.multi_select,
    });
    if let Some(allowed) = question.allow_custom_answer {
        value["allowCustomAnswer"] = allowed.into();
    }
    if let Some(required) = question.required {
        value["required"] = required.into();
    }
    if let Some(least) = question.min_selections {
        value["minSelections"] = least.into();
    }
    read(value)
}

#[cfg(test)]
mod tests {
    use vanish_acp::Decision;

    use super::*;

    #[test]
    fn the_app_learns_how_many_choices_the_agent_asks_for() {
        let items = json!({"type": "string", "enum": ["a", "b", "c"]});
        let schema = json!({
            "properties": {
                "two": {"type": "array", "minItems": 2, "items": items},
                "any": {"type": "array", "items": items},
            },
            "required": ["two"],
        });
        let form = Form::parse(&schema, "Which?").unwrap();
        let [two, any] = form.questions.as_slice() else {
            panic!("{form:?}");
        };
        let (two, any) = (question(two).unwrap(), question(any).unwrap());
        assert_eq!((two.min_selections, two.required), (Some(2), Some(true)));
        assert_eq!((any.min_selections, any.required), (None, None));
    }

    #[test]
    fn a_decision_chooses_an_option_the_agent_offered() {
        let params = json!({"options": [
            {"optionId": "once", "kind": "allow_once", "name": "Allow"},
            {"optionId": "no", "kind": "reject_once", "name": "Reject"},
        ]});
        let always = selected(&params, &["allow_always", "allow_once"]);
        assert_eq!(always["outcome"]["optionId"], "once");
        assert_eq!(selected(&params, &["reject_always"]), cancelled());
        for decision in [
            Decision::Accept,
            Decision::AcceptForSession,
            Decision::Cancel,
        ] {
            let option = json!({"decision": decision, "label": "x"});
            assert!(read::<vanish_contracts::ProviderApprovalOption>(option).is_some());
        }
    }
}
