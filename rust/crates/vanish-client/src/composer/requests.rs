//! What an agent waits for: approvals, questions, a plan, a secret, a move to another machine.

use std::collections::HashMap;

use vanish_contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2HandoffRequestStatus as HandoffStatus,
    OrchestrationV2PendingRuntimeRequestSummaryKind as Kind,
    OrchestrationV2PlanArtifactProposedPlanStatus as PlanStatus,
    OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2RuntimeRequestStatus as RequestStatus,
    OrchestrationV2SecretRequestStatus as SecretStatus, OrchestrationV2TurnItemApprovalRequest,
    OrchestrationV2TurnItemSecretRequest, OrchestrationV2TurnItemUserInputRequest,
    ProviderApprovalDecision, ProviderApprovalFullAccessOverride as Override,
    ProviderInteractionMode, ThreadHandoffBoundary, ThreadHandoffOptionsOutput,
    ThreadHandoffScheduleInput, ThreadId,
};

use super::turn::{active_run, latest_executed};
use super::visible_text::{VisibleText, visible_text};
use crate::chat::{ChatData, Plan, RuntimeRequest, TurnItem};
use crate::{Id, Threads};

const GONE: &str = "The agent's process is gone, so this can no longer be answered. Stop the turn or send a new message to go on.";
const ASK_RULE: &str = "Full access skips approvals, but an ask rule in the agent's own settings matches this action, so it still asks. Remove or narrow that rule to stop these prompts.";
const PROVIDER_CHECK: &str = "Full access skips approvals, but the agent still stops for a few safety checks of its own that no setting can skip, such as a delete whose path it can't verify. Vanish can't turn these off, so check the request and approve it if it's what you expect.";

/// One thing the agent waits for.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRequest {
    pub id: Id,
    pub chat: Id,
    /// The title of the child chat that asks.
    pub from: Option<String>,
    /// Why it can no longer be answered.
    pub problem: Option<&'static str>,
    pub ask: Ask,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Approval(Approval),
    Question(QuestionSet),
    Plan(ProposedPlan),
    Secret(SecretAsk),
    /// The places to move to; `None` while they are not known.
    Handoff(Option<Box<HandoffReview>>),
}

/// An action to allow or decline.
#[derive(Debug, Clone, PartialEq)]
pub struct Approval {
    pub title: &'static str,
    pub app_name: Option<String>,
    pub text: VisibleText,
    /// Draws the text as code.
    pub language: Option<&'static str>,
    pub patch: Option<String>,
    pub reason: Option<String>,
    /// Why it asks although everything is allowed.
    pub why_asked: Option<&'static str>,
    pub options: Vec<ApprovalOption>,
    pub supports_feedback: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalOption {
    pub decision: ProviderApprovalDecision,
    pub label: String,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuestionSet {
    pub questions: Vec<Question>,
    pub dismissible: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionChoice>,
    pub multi_select: bool,
    pub min_selections: Option<u64>,
    pub allow_custom_answer: bool,
    pub required: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuestionChoice {
    pub label: String,
    pub description: String,
    pub value: String,
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedPlan {
    pub title: String,
    pub markdown: String,
}

/// A secret the agent asks for. The value the user types is no part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretAsk {
    pub label: String,
    pub reason: String,
    pub url: Option<String>,
    pub fields: Vec<SecretField>,
    /// The agent's commands can read it from a private file.
    pub to_file: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretField {
    /// Empty for a request of one value without a name.
    pub name: String,
    pub label: String,
    pub placeholder: Option<String>,
    pub secret: bool,
    pub optional: bool,
}

/// One source preview, shared by every destination in the picker.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HandoffReview {
    pub checking: bool,
    pub places: Vec<HandoffPlace>,
    pub preview: Option<HandoffPreview>,
    pub proposed: Option<String>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffPreview {
    pub estimate: String,
    pub included: String,
    pub paths: String,
    pub omissions: String,
    pub revision: String,
}

impl HandoffReview {
    /// Keep a revision with what the user saw, including paths beyond the displayed sample.
    #[must_use]
    pub fn new(options: &ThreadHandoffOptionsOutput, places: Vec<HandoffPlace>) -> Self {
        let preview = options.preview.as_ref().map(|preview| {
            let count = preview.untracked_count;
            let name = if options.scratch == Some(true) {
                "file"
            } else {
                "untracked file"
            };
            let plural = if count == 1 { "" } else { "s" };
            let shown = preview.untracked.len();
            let limit = if count > shown as u64 {
                format!(" (first {shown} shown)")
            } else {
                String::new()
            };
            HandoffPreview {
                estimate: crate::panel::machine::bytes(preview.estimated_bytes),
                included: format!("{count} {name}{plural} included{limit}"),
                paths: preview.untracked.join("\n"),
                omissions: preview.omissions.join("\n"),
                revision: preview.revision.clone(),
            }
        });
        Self {
            checking: options.checking,
            places,
            preview,
            ..Self::default()
        }
    }
}

/// A machine the chat could go on at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffPlace {
    pub environment: String,
    pub label: String,
    pub problem: Option<String>,
    pub projects: Vec<HandoffProject>,
    pub accounts: Vec<HandoffAccount>,
    /// It only lacks the project, which can be added there.
    pub lacks_project: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffAccount {
    pub project_id: Option<String>,
    pub instance_id: String,
    pub label: String,
    pub model: String,
    pub suggested: bool,
    pub problem: Option<String>,
    /// An opaque value for the picker. Only Rust reads the destination it represents.
    pub selection: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffProject {
    pub id: String,
    pub title: String,
    pub path: String,
}

fn is_approval(kind: Kind) -> bool {
    match kind {
        Kind::Command
        | Kind::FileRead
        | Kind::FileChange
        | Kind::McpElicitation
        | Kind::Permission => true,
        Kind::UserInput | Kind::DynamicToolCall | Kind::AuthRefresh => false,
    }
}

fn approval_title(kind: Kind) -> &'static str {
    match kind {
        Kind::FileRead => "File read approval",
        Kind::FileChange => "File change approval",
        Kind::McpElicitation => "App permission approval",
        Kind::Permission => "App access approval",
        _ => "Command approval",
    }
}

/// The one that is meant most often comes first, the one that ends the turn last.
fn rank(decision: ProviderApprovalDecision) -> u8 {
    match decision {
        ProviderApprovalDecision::Accept => 0,
        ProviderApprovalDecision::AcceptForSession => 1,
        ProviderApprovalDecision::AcceptAlways => 2,
        ProviderApprovalDecision::Decline => 3,
        ProviderApprovalDecision::Cancel => 4,
    }
}

fn approval_options(item: Option<&OrchestrationV2TurnItemApprovalRequest>) -> Vec<ApprovalOption> {
    let sent = item.and_then(|item| item.options.as_ref());
    let mut options: Vec<ApprovalOption> = match sent {
        Some(options) => options
            .iter()
            .map(|option| ApprovalOption {
                decision: option.decision,
                label: if option.scope.is_some() {
                    "Always allow in this project".to_owned()
                } else {
                    option.label.clone()
                },
                warning: option.warning.clone(),
            })
            .collect(),
        None => [
            (ProviderApprovalDecision::Accept, "Approve"),
            (
                ProviderApprovalDecision::AcceptForSession,
                "Always allow this session",
            ),
            (ProviderApprovalDecision::Decline, "Decline"),
            (ProviderApprovalDecision::Cancel, "Cancel turn"),
        ]
        .into_iter()
        .map(|(decision, label)| ApprovalOption {
            decision,
            label: label.to_owned(),
            warning: None,
        })
        .collect(),
    };
    options.sort_by_key(|option| rank(option.decision));
    options
}

/// The change an approval is about, when the provider sent it.
fn patch(data: &ChatData, request: &RuntimeRequest) -> Option<String> {
    let step = data
        .nodes
        .get(request.node_id.as_str())
        .and_then(|node| node.parent_node_id.as_ref())?;
    data.turn_items
        .values()
        .rev()
        .find_map(|item| match &**item {
            TurnItem::FileChange(change) if change.node_id.as_ref() == Some(step) => {
                change.diff_str.clone().filter(|diff| !diff.is_empty())
            }
            _ => None,
        })
}

fn approval(data: &ChatData, request: &RuntimeRequest) -> Approval {
    let item = data
        .turn_items
        .values()
        .rev()
        .find_map(|item| match &**item {
            TurnItem::ApprovalRequest(item) if item.request_id == request.id => Some(&**item),
            _ => None,
        });
    let text = item.and_then(|item| item.prompt.as_deref());
    let supports_feedback = matches!(
        &request.response_capability,
        Capability::Live(live) if live.supports_feedback == Some(true)
    );
    Approval {
        title: approval_title(request.kind),
        app_name: item.and_then(|item| item.app_name.clone()),
        text: visible_text(text.unwrap_or_default()),
        language: (request.kind == Kind::Command).then_some("bash"),
        patch: (request.kind == Kind::FileChange)
            .then(|| patch(data, request))
            .flatten(),
        reason: item.and_then(|item| item.reason.clone()),
        why_asked: item
            .and_then(|item| item.full_access_override)
            .map(|why| match why {
                Override::AskRule => ASK_RULE,
                Override::ProviderCheck => PROVIDER_CHECK,
            }),
        options: approval_options(item),
        supports_feedback,
    }
}

fn questions(item: &OrchestrationV2TurnItemUserInputRequest, dismissible: bool) -> QuestionSet {
    let questions = item
        .questions
        .iter()
        .map(|question| Question {
            id: question.id.clone(),
            header: question.header.clone(),
            question: question.question.clone(),
            options: question
                .options
                .iter()
                .map(|option| QuestionChoice {
                    label: option.label.clone(),
                    description: option.description.clone(),
                    value: option.value.clone().unwrap_or_else(|| option.label.clone()),
                    preview: option.preview.clone(),
                })
                .collect(),
            multi_select: question.multi_select == Some(true),
            min_selections: question.min_selections,
            allow_custom_answer: question.allow_custom_answer != Some(false),
            required: question.required,
        })
        .collect();
    QuestionSet {
        questions,
        dismissible,
    }
}

fn secret(item: &OrchestrationV2TurnItemSecretRequest) -> SecretAsk {
    let fields = match &item.fields {
        None => vec![SecretField {
            name: String::new(),
            label: item.label.clone(),
            placeholder: Some(
                item.placeholder
                    .clone()
                    .unwrap_or_else(|| "Paste the secret".to_owned()),
            ),
            secret: true,
            optional: false,
        }],
        Some(fields) => fields
            .iter()
            .map(|field| SecretField {
                name: field.name.clone(),
                label: field.label.clone(),
                placeholder: field.placeholder.clone(),
                secret: field.secret != Some(false),
                optional: field.optional == Some(true),
            })
            .collect(),
    };
    SecretAsk {
        label: item.label.clone(),
        reason: item.reason.trim().to_owned(),
        // An agent can write anything here: only a web page is opened.
        url: item
            .url
            .clone()
            .filter(|url| url.starts_with("https://") || url.starts_with("http://")),
        fields,
        to_file: item.delivery.is_some(),
    }
}

/// The plan the user can say yes to now: the newest one, when the agent rests. A message can be
/// sent to plan in a chat that builds.
fn plan(data: &ChatData) -> Option<(Id, ProposedPlan)> {
    let last = latest_executed(data).and_then(|run| run.modes);
    let modes = [
        Some(data.thread.interaction_mode),
        last.map(|own| own.interaction_mode),
    ];
    if !modes.contains(&Some(ProviderInteractionMode::Plan)) || active_run(data).is_some() {
        return None;
    }
    let plan = data.plans.values().rev().find_map(|plan| match &**plan {
        Plan::ProposedPlan(plan) if plan.status == PlanStatus::Active => Some(plan),
        _ => None,
    })?;
    let in_item = || {
        data.turn_items
            .values()
            .rev()
            .find_map(|item| match &**item {
                TurnItem::ProposedPlan(item) if item.plan_id == plan.id => {
                    Some(item.markdown.clone())
                }
                _ => None,
            })
    };
    let markdown = if plan.markdown.trim().is_empty() {
        in_item()?
    } else {
        plan.markdown.clone()
    };
    let title = markdown
        .lines()
        .find_map(|line| {
            let text = line.trim_start_matches('#');
            let level = line.len() - text.len();
            let heading = (1..=6).contains(&level) && text.starts_with(char::is_whitespace);
            heading.then(|| text.trim()).filter(|text| !text.is_empty())
        })
        .unwrap_or("Proposed plan")
        .to_owned();
    Some((plan.id.as_str().into(), ProposedPlan { title, markdown }))
}

/// The machines to move to. The one the agent proposed comes first.
#[must_use]
pub fn handoff_places(options: &ThreadHandoffOptionsOutput) -> Vec<HandoffPlace> {
    places(options, None)
}

/// The run is the one the menu showed, even if a different turn started before preflight.
///
/// # Errors
/// If the server can no longer offer that turn.
pub fn scheduled_places(
    options: &ThreadHandoffOptionsOutput,
    run: &str,
) -> Result<Vec<HandoffPlace>, String> {
    let boundary = options
        .boundary
        .as_ref()
        .filter(|boundary| boundary.run_id.as_str() == run)
        .ok_or("That turn has ended or changed. Check the thread before moving it.")?;
    Ok(places(options, Some(boundary)))
}

/// Reunite the selected account with its turn and the user's explicit stop choice.
///
/// # Errors
/// When the selection is incomplete or from the idle dialog.
pub fn scheduled_move(
    thread_id: ThreadId,
    selection: &str,
    stop_first: bool,
) -> Result<ThreadHandoffScheduleInput, String> {
    let (target, boundary) =
        vanish_contracts::json::from_str(selection).map_err(|error| error.to_string())?;
    Ok(ThreadHandoffScheduleInput {
        thread_id,
        target,
        boundary,
        stop_first,
        continuation_prompt: None,
        preview_revision: None,
    })
}

fn places(
    options: &ThreadHandoffOptionsOutput,
    boundary: Option<&ThreadHandoffBoundary>,
) -> Vec<HandoffPlace> {
    options
        .options
        .iter()
        .map(|option| {
            let projects: Vec<_> = option
                .project_choices
                .iter()
                .flatten()
                .map(|project| HandoffProject {
                    id: project.id.as_str().to_owned(),
                    title: project.title.clone(),
                    path: project.workspace_root.clone(),
                })
                .collect();
            let accounts: Vec<_> = option
                .targets
                .iter()
                .flatten()
                .filter_map(|target| {
                    let problem = target.reason.clone().or_else(|| {
                        (!target.model_available || target.project_enabled == Some(false))
                            .then(|| "This account cannot run this model here.".to_owned())
                    });
                    Some(HandoffAccount {
                        project_id: target.project.as_ref().map(|p| p.id.as_str().to_owned()),
                        instance_id: target.instance_id.as_str().to_owned(),
                        label: target.label.clone(),
                        model: target.model.clone(),
                        suggested: problem.is_none()
                            && option.suggested_instance_id.as_ref() == Some(&target.instance_id),
                        problem,
                        selection: match boundary {
                            None => serde_json::to_string(target),
                            Some(boundary) => serde_json::to_string(&(target, boundary)),
                        }
                        .ok()?,
                    })
                })
                .collect();
            let lacks_project = option.targets.is_some()
                && option.project_selection_required == Some(true)
                && projects.is_empty();
            // A server from before account selection would ignore the choice.
            let problem = if accounts.is_empty() {
                option.reason.clone().or_else(|| {
                    Some("Update Vanish on the sending machine to choose an account.".to_owned())
                })
            } else {
                None
            };
            HandoffPlace {
                environment: option.environment_id.as_str().to_owned(),
                label: option.label.clone(),
                problem,
                projects,
                accounts,
                lacks_project,
            }
        })
        .collect()
}

/// The approvals and questions of a chat, oldest first.
fn runtime_requests(data: &ChatData, from: Option<&str>) -> Vec<AgentRequest> {
    let mut found = Vec::new();
    for request in data.runtime_requests.values() {
        if request.status != RequestStatus::Pending {
            continue;
        }
        let by_message = matches!(request.response_capability, Capability::Message(_));
        let ask = if is_approval(request.kind) {
            Ask::Approval(approval(data, request))
        } else if request.kind == Kind::UserInput && from.is_none() {
            let item = data
                .turn_items
                .values()
                .rev()
                .find_map(|item| match &**item {
                    TurnItem::UserInputRequest(item) if item.request_id == request.id => {
                        Some(&**item)
                    }
                    _ => None,
                });
            let Some(item) = item else { continue };
            Ask::Question(questions(item, by_message || item.response_mode.is_some()))
        } else {
            continue;
        };
        let live = by_message || matches!(request.response_capability, Capability::Live(_));
        found.push(AgentRequest {
            id: request.id.as_str().into(),
            chat: data.thread.id.as_str().into(),
            from: from.map(str::to_owned),
            problem: (!live).then_some(GONE),
            ask,
        });
    }
    found
}

/// What a child chat asks its user: only approvals are answered from the parent.
#[must_use]
pub fn child_requests(data: &ChatData, title: &str) -> Vec<AgentRequest> {
    runtime_requests(data, Some(title))
}

/// Everything a chat waits for. `places` are the known answers to where a chat can move, by the
/// id of the request.
#[must_use]
pub fn requests(data: &ChatData, places: &HashMap<Id, HandoffReview>) -> Vec<AgentRequest> {
    let chat: Id = data.thread.id.as_str().into();
    let own = |id: Id, ask: Ask| AgentRequest {
        id,
        chat: chat.clone(),
        from: None,
        problem: None,
        ask,
    };
    let mut found = runtime_requests(data, None);
    for item in data.turn_items.values() {
        match &**item {
            TurnItem::SecretRequest(item) if item.secret_status == SecretStatus::Pending => {
                found.push(own(item.id.as_str().into(), Ask::Secret(secret(item))));
            }
            TurnItem::HandoffRequest(item) if item.handoff_status == HandoffStatus::Pending => {
                let id: Id = item.id.as_str().into();
                let places = places.get(&id).cloned().map(|mut review| {
                    let proposed = item.environment_id.as_ref().map(|id| id.as_str());
                    review
                        .places
                        .sort_by_key(|place| Some(place.environment.as_str()) != proposed);
                    review.proposed.clone_from(&item.continuation_prompt);
                    Box::new(review)
                });
                found.push(own(id, Ask::Handoff(places)));
            }
            _ => {}
        }
    }
    found.extend(plan(data).map(|(id, plan)| own(id, Ask::Plan(plan))));
    found
}

/// Whether an item of the chat is one that asks the user something.
#[must_use]
pub fn is_request(data: &ChatData, item: &str) -> bool {
    data.turn_items.get(item).is_some_and(|item| {
        matches!(
            &**item,
            TurnItem::ApprovalRequest(_)
                | TurnItem::UserInputRequest(_)
                | TurnItem::SecretRequest(_)
                | TurnItem::HandoffRequest(_)
        )
    })
}

/// The child chats that wait for an approval, with their titles.
#[must_use]
pub fn asking_children(chat: &str, threads: &Threads) -> Vec<(Id, String)> {
    threads
        .iter()
        .filter(|(_, thread)| {
            let lineage = &thread.lineage;
            lineage.relationship_to_parent == Some(Relationship::Subagent)
                && lineage
                    .parent_thread_id
                    .as_ref()
                    .is_some_and(|parent| parent.as_str() == chat)
                && thread
                    .pending_runtime_request
                    .as_ref()
                    .is_some_and(|request| is_approval(request.kind))
        })
        .map(|(id, thread)| (id.clone(), thread.title.clone()))
        .collect()
}
