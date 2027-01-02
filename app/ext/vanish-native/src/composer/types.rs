//! What TSX sees of the composer. Named and ordered as `app/src/features/composer/data.ts`.

use nsh_core::JsonValue;
use nsh_core::prelude::*;
use vanish_client::Phase;
use vanish_client::composer as logic;
use vanish_client::contracts::{self, ChatAttachment};

use crate::live;
use crate::sidebar::SidebarMark;
use crate::threads::Provider;

#[allow(clippy::cast_precision_loss)]
fn millis(at: i64) -> f64 {
    at as f64
}

#[allow(clippy::cast_precision_loss)]
fn count(number: u64) -> f64 {
    number as f64
}

fn small(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

fn all<A, B: From<A>>(items: Vec<A>) -> Vec<B> {
    items.into_iter().map(B::from).collect()
}

/// What the agent may do without asking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum ComposerRuntimeMode {
    #[prop(rename = "approval-required")]
    ApprovalRequired,
    #[prop(rename = "auto-accept-edits")]
    AutoAcceptEdits,
    Auto,
    #[default]
    #[prop(rename = "full-access")]
    FullAccess,
}

impl From<contracts::RuntimeMode> for ComposerRuntimeMode {
    fn from(mode: contracts::RuntimeMode) -> Self {
        match mode {
            contracts::RuntimeMode::ApprovalRequired => Self::ApprovalRequired,
            contracts::RuntimeMode::AutoAcceptEdits => Self::AutoAcceptEdits,
            contracts::RuntimeMode::Auto => Self::Auto,
            contracts::RuntimeMode::FullAccess => Self::FullAccess,
        }
    }
}

impl From<ComposerRuntimeMode> for contracts::RuntimeMode {
    fn from(mode: ComposerRuntimeMode) -> Self {
        match mode {
            ComposerRuntimeMode::ApprovalRequired => Self::ApprovalRequired,
            ComposerRuntimeMode::AutoAcceptEdits => Self::AutoAcceptEdits,
            ComposerRuntimeMode::Auto => Self::Auto,
            ComposerRuntimeMode::FullAccess => Self::FullAccess,
        }
    }
}

/// A permission mode that the user's own settings of the agent turn off.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerModeLimit {
    pub mode: ComposerRuntimeMode,
    pub why: String,
}

/// A key the user pasted. It goes nowhere but into the dialog that names it.
#[derive(Clone, Default, PartialEq, JsObject)]
pub struct ComposerPastedKey {
    pub name: String,
    pub value: String,
}

/// Whether the agent works or only plans.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum ComposerInteractionMode {
    #[default]
    Default,
    Plan,
}

impl From<contracts::ProviderInteractionMode> for ComposerInteractionMode {
    fn from(mode: contracts::ProviderInteractionMode) -> Self {
        match mode {
            contracts::ProviderInteractionMode::Default => Self::Default,
            contracts::ProviderInteractionMode::Plan => Self::Plan,
        }
    }
}

impl From<ComposerInteractionMode> for contracts::ProviderInteractionMode {
    fn from(mode: ComposerInteractionMode) -> Self {
        match mode {
            ComposerInteractionMode::Default => Self::Default,
            ComposerInteractionMode::Plan => Self::Plan,
        }
    }
}

/// What a message is sent with, beside its model.
#[derive(Debug, Clone, Copy, Default, PartialEq, JsObject)]
pub struct ComposerModes {
    pub runtime_mode: ComposerRuntimeMode,
    pub interaction_mode: ComposerInteractionMode,
}

impl From<contracts::OrchestrationV2RunModes> for ComposerModes {
    fn from(modes: contracts::OrchestrationV2RunModes) -> Self {
        Self {
            runtime_mode: modes.runtime_mode.into(),
            interaction_mode: modes.interaction_mode.into(),
        }
    }
}

impl From<ComposerModes> for contracts::OrchestrationV2RunModes {
    fn from(modes: ComposerModes) -> Self {
        Self {
            runtime_mode: modes.runtime_mode.into(),
            interaction_mode: modes.interaction_mode.into(),
        }
    }
}

/// A chat on a server.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerChat {
    pub server: String,
    pub thread: String,
}

/// Whether anything can be sent.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerStatus {
    pub connected: bool,
    pub agent: Option<ComposerAgent>,
    /// The name of the server.
    pub server: String,
    /// Not connected, and it stays so until the user tries again.
    pub given_up: bool,
    /// Why it cannot be reached.
    pub reason: Option<String>,
    /// Why nothing can be sent now.
    pub blocked: Option<String>,
    pub started: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum ComposerAgentTone {
    Finished,
    Working,
    Waiting,
    Failed,
    Stopped,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerAgent {
    pub tone: ComposerAgentTone,
    pub title: String,
    pub detail: String,
    pub explanation: String,
    pub release_after_run: Option<String>,
}

impl From<vanish_client::sidebar::AgentLine> for ComposerAgent {
    fn from(line: vanish_client::sidebar::AgentLine) -> Self {
        use vanish_client::sidebar::AgentTone;
        Self {
            tone: match line.tone {
                AgentTone::Finished => ComposerAgentTone::Finished,
                AgentTone::Working => ComposerAgentTone::Working,
                AgentTone::Waiting => ComposerAgentTone::Waiting,
                AgentTone::Failed => ComposerAgentTone::Failed,
                AgentTone::Stopped => ComposerAgentTone::Stopped,
                AgentTone::Unknown => ComposerAgentTone::Unknown,
            },
            title: line.title.into(),
            detail: line.detail,
            explanation: line.explanation,
            release_after_run: line.release_after_run,
        }
    }
}

/// What the next message is sent with.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerChoice {
    pub selection: Option<ComposerModelSelection>,
    pub runtime_mode: ComposerRuntimeMode,
    pub interaction_mode: ComposerInteractionMode,
}

/// The value of one option of a model.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerOptionValue {
    pub id: String,
    pub value: String,
}

/// An account, a model and its options.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerModelSelection {
    pub instance_id: String,
    pub model: String,
    pub options: Vec<ComposerOptionValue>,
}

impl From<logic::Selection> for ComposerModelSelection {
    fn from(selection: logic::Selection) -> Self {
        let options = selection.options.into_iter();
        Self {
            instance_id: selection.instance,
            model: selection.model,
            options: options
                .map(|option| ComposerOptionValue {
                    id: option.id,
                    value: option.value,
                })
                .collect(),
        }
    }
}

impl From<ComposerModelSelection> for logic::Selection {
    fn from(selection: ComposerModelSelection) -> Self {
        let options = selection.options.into_iter();
        Self {
            instance: selection.instance_id,
            model: selection.model,
            options: options
                .map(|option| logic::OptionValue {
                    id: option.id,
                    value: option.value,
                })
                .collect(),
        }
    }
}

/// One value an option can have.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerOptionChoice {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
}

/// How an option is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerOptionType {
    Select,
    Boolean,
}

/// What an option is about, when the composer treats it apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerOptionRole {
    Reasoning,
}

/// Something a model lets one choose.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerModelOption {
    pub id: String,
    pub label: String,
    pub r#type: ComposerOptionType,
    pub role: Option<ComposerOptionRole>,
    pub choices: Vec<ComposerOptionChoice>,
    pub default_value: Option<String>,
}

impl From<logic::ModelOption> for ComposerModelOption {
    fn from(option: logic::ModelOption) -> Self {
        let choices = option.choices.into_iter();
        Self {
            id: option.id,
            label: option.label,
            r#type: match option.kind {
                logic::OptionKind::Select => ComposerOptionType::Select,
                logic::OptionKind::Boolean => ComposerOptionType::Boolean,
            },
            role: option.role.map(|role| match role {
                logic::OptionRole::Reasoning => ComposerOptionRole::Reasoning,
            }),
            choices: choices
                .map(|choice| ComposerOptionChoice {
                    id: choice.id,
                    label: choice.label,
                    description: choice.description,
                })
                .collect(),
            default_value: option.default_value,
        }
    }
}

/// A model of an account.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerModel {
    pub slug: String,
    pub name: String,
    pub is_new: bool,
    pub is_legacy: bool,
    pub options: Vec<ComposerModelOption>,
}

impl From<logic::Model> for ComposerModel {
    fn from(model: logic::Model) -> Self {
        Self {
            slug: model.slug,
            name: model.name,
            is_new: model.is_new,
            is_legacy: model.is_legacy,
            options: all(model.options),
        }
    }
}

/// A limit of an account, as the official program reports it.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerUsageWindow {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    pub resets_at: Option<f64>,
}

/// A provider signed in with one account.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerProvider {
    pub instance_id: String,
    /// Null for the replay agent, which is nobody's program.
    pub driver: Option<Provider>,
    pub label: String,
    pub problem: Option<String>,
    pub models: Vec<ComposerModel>,
    pub runtime_modes: Vec<ComposerRuntimeMode>,
    pub supports_plan: bool,
    pub limits: Vec<ComposerUsageWindow>,
}

impl From<logic::ProviderInstance> for ComposerProvider {
    fn from(provider: logic::ProviderInstance) -> Self {
        let limits = provider.limits.into_iter();
        Self {
            instance_id: provider.instance,
            driver: match provider.driver {
                logic::Driver::Claude => Some(Provider::Claude),
                logic::Driver::Codex => Some(Provider::Codex),
                logic::Driver::Antigravity => Some(Provider::Antigravity),
                logic::Driver::Devin => Some(Provider::Devin),
                logic::Driver::Grok => Some(Provider::Grok),
                logic::Driver::Replay => None,
            },
            label: provider.label,
            problem: provider.problem,
            models: all(provider.models),
            runtime_modes: all(provider.runtime_modes),
            supports_plan: provider.supports_plan,
            limits: limits
                .map(|limit| ComposerUsageWindow {
                    id: limit.id,
                    label: limit.label,
                    used_percent: limit.used_percent,
                    resets_at: limit.resets_at.map(millis),
                })
                .collect(),
        }
    }
}

/// How full the agent's memory of the chat is.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerContextUse {
    pub used_tokens: f64,
    pub max_tokens: Option<f64>,
    /// The agent can say what fills it.
    pub tells_parts: bool,
}

impl ComposerContextUse {
    pub(super) fn of(context: logic::ContextUse, tells_parts: bool) -> Self {
        Self {
            used_tokens: count(context.used),
            max_tokens: context.max.map(count),
            tells_parts,
        }
    }
}

/// One tool server or file of what fills the agent's memory.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerContextItem {
    pub name: String,
    pub tokens: f64,
}

/// Something that fills the agent's memory of the chat, such as its tools.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerContextPart {
    pub name: String,
    pub tokens: f64,
    pub items: Vec<ComposerContextItem>,
}

impl From<logic::ContextPart> for ComposerContextPart {
    fn from(part: logic::ContextPart) -> Self {
        let items = part.items.into_iter();
        Self {
            name: part.name,
            tokens: count(part.tokens),
            items: items
                .map(|(name, tokens)| ComposerContextItem {
                    name,
                    tokens: count(tokens),
                })
                .collect(),
        }
    }
}

/// What the agent does now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum ComposerTurnPhase {
    #[default]
    Idle,
    Starting,
    Running,
    Stopping,
}

/// The turn a message would follow or reach.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerTurn {
    pub phase: ComposerTurnPhase,
    pub run_id: Option<String>,
    pub can_steer: bool,
    pub stop_timed_out: bool,
    pub can_resume: bool,
}

impl From<logic::Turn> for ComposerTurn {
    fn from(turn: logic::Turn) -> Self {
        Self {
            phase: match turn.phase {
                logic::TurnPhase::Idle => ComposerTurnPhase::Idle,
                logic::TurnPhase::Starting => ComposerTurnPhase::Starting,
                logic::TurnPhase::Running => ComposerTurnPhase::Running,
                logic::TurnPhase::Stopping => ComposerTurnPhase::Stopping,
            },
            run_id: turn.run.map(|run| run.to_string()),
            can_steer: turn.can_steer,
            stop_timed_out: turn.stop_timed_out,
            can_resume: turn.can_resume,
        }
    }
}

/// A picture is shown; any other file has its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerAttachmentKind {
    Image,
    File,
}

/// How far an attachment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerAttachmentState {
    Preparing,
    Uploading,
    Ready,
    Failed,
}

/// A file of a message.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerAttachment {
    pub id: String,
    /// The local UI handle changes on restart. The prepared file keeps its id.
    pub prepared_id: Option<String>,
    pub name: String,
    pub kind: ComposerAttachmentKind,
    pub size_bytes: f64,
    /// An address for `Image`.
    pub preview: Option<String>,
    /// Its text can be looked at.
    pub text: bool,
    pub state: ComposerAttachmentState,
    pub progress: Option<u32>,
    pub problem: Option<String>,
}

/// The start of an attached file.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerFileText {
    pub text: String,
    /// The file goes on.
    pub cut: bool,
}

impl From<logic::FileText> for ComposerFileText {
    fn from(file: logic::FileText) -> Self {
        Self {
            text: file.text,
            cut: file.cut,
        }
    }
}

/// A file that the server has.
pub fn stored(attachment: ChatAttachment) -> Option<ComposerAttachment> {
    let (id, name, kind, size) = match attachment {
        ChatAttachment::Image(image) => (
            image.id,
            image.name,
            ComposerAttachmentKind::Image,
            image.size_bytes,
        ),
        ChatAttachment::File(file) => (
            file.id,
            file.name,
            ComposerAttachmentKind::File,
            file.size_bytes,
        ),
        ChatAttachment::Unknown(_) => return None,
    };
    Some(ComposerAttachment {
        prepared_id: Some(id.clone()),
        id,
        name,
        kind,
        size_bytes: count(size),
        preview: None,
        text: false,
        state: ComposerAttachmentState::Ready,
        progress: None,
        problem: None,
    })
}

/// A message that waits.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerQueuedMessage {
    pub run_id: String,
    pub text: String,
    pub attachments: Vec<ComposerAttachment>,
    pub from: Option<String>,
    pub automation: Option<String>,
    /// Its permissions, where the chat has others by now.
    pub runtime_mode: Option<ComposerRuntimeMode>,
    /// Whether it plans or builds, where the chat does the other by now.
    pub interaction_mode: Option<ComposerInteractionMode>,
    pub held: Option<String>,
    pub saving: bool,
}

impl From<logic::QueuedMessage> for ComposerQueuedMessage {
    fn from(message: logic::QueuedMessage) -> Self {
        Self {
            run_id: message.run.to_string(),
            text: message.text,
            attachments: message.attachments.into_iter().filter_map(stored).collect(),
            from: message.from,
            automation: message.automation.map(|task| task.to_string()),
            runtime_mode: message.runtime_mode.map(Into::into),
            interaction_mode: message.interaction_mode.map(Into::into),
            held: message.held,
            saving: message.saving,
        }
    }
}

/// What the agent works towards over several turns.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerGoal {
    pub title: String,
    pub objective: String,
    pub progress: String,
    pub active: bool,
    pub can_resume: bool,
    pub can_clear: bool,
}

impl From<logic::Goal> for ComposerGoal {
    fn from(goal: logic::Goal) -> Self {
        Self {
            title: goal.title.to_owned(),
            objective: goal.objective,
            progress: goal.progress,
            active: goal.active,
            can_resume: goal.can_resume,
            can_clear: goal.can_clear,
        }
    }
}

/// What a goal can be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerGoalAction {
    Resume,
    Clear,
}

/// How serious a notice is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerNoticeTone {
    Info,
    Warning,
    Error,
}

/// What a notice offers to do.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerNoticeAction {
    pub id: String,
    pub label: String,
}

/// Something to know before sending.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerNotice {
    pub id: String,
    pub tone: ComposerNoticeTone,
    pub title: String,
    pub detail: Option<String>,
    pub actions: Vec<ComposerNoticeAction>,
    pub dismissible: bool,
}

/// `14:05` today, `Fri 14:05` within a week, else with the date.
fn clock(at: i64) -> Option<String> {
    let zone = jiff::tz::TimeZone::system();
    let at = jiff::Timestamp::from_millisecond(at)
        .ok()?
        .to_zoned_datetime(zone);
    let days = at
        .date()
        .since(jiff::ZonedDateTime::now().date())
        .ok()?
        .get_days();
    let form = match days {
        0 => "%H:%M",
        -6..=6 => "%a %H:%M",
        _ => "%b %-d, %H:%M",
    };
    Some(at.strftime(form).to_string())
}

impl From<logic::Notice> for ComposerNotice {
    fn from(notice: logic::Notice) -> Self {
        Self {
            id: notice.id,
            tone: match notice.tone {
                logic::Tone::Info => ComposerNoticeTone::Info,
                logic::Tone::Warning => ComposerNoticeTone::Warning,
                logic::Tone::Error => ComposerNoticeTone::Error,
            },
            title: notice.title,
            detail: match notice.detail {
                logic::Detail::None => None,
                logic::Detail::Text(text) => Some(text),
                logic::Detail::Time { before, at } => clock(at).map(|at| format!("{before} {at}")),
            },
            actions: notice
                .actions
                .into_iter()
                .map(|(action, label)| ComposerNoticeAction {
                    id: action.name().to_owned(),
                    label: label.to_owned(),
                })
                .collect(),
            dismissible: notice.dismissible,
        }
    }
}

/// An answer to an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerApprovalDecision {
    #[prop(rename = "accept")]
    Accept,
    #[prop(rename = "acceptForSession")]
    AcceptForSession,
    #[prop(rename = "acceptAlways")]
    AcceptAlways,
    #[prop(rename = "decline")]
    Decline,
    #[prop(rename = "cancel")]
    Cancel,
}

impl From<contracts::ProviderApprovalDecision> for ComposerApprovalDecision {
    fn from(decision: contracts::ProviderApprovalDecision) -> Self {
        use contracts::ProviderApprovalDecision as Theirs;
        match decision {
            Theirs::Accept => Self::Accept,
            Theirs::AcceptForSession => Self::AcceptForSession,
            Theirs::AcceptAlways => Self::AcceptAlways,
            Theirs::Decline => Self::Decline,
            Theirs::Cancel => Self::Cancel,
        }
    }
}

impl From<ComposerApprovalDecision> for contracts::ProviderApprovalDecision {
    fn from(decision: ComposerApprovalDecision) -> Self {
        match decision {
            ComposerApprovalDecision::Accept => Self::Accept,
            ComposerApprovalDecision::AcceptForSession => Self::AcceptForSession,
            ComposerApprovalDecision::AcceptAlways => Self::AcceptAlways,
            ComposerApprovalDecision::Decline => Self::Decline,
            ComposerApprovalDecision::Cancel => Self::Cancel,
        }
    }
}

/// One answer an approval offers.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerApprovalOption {
    pub decision: ComposerApprovalDecision,
    pub label: String,
    pub warning: Option<String>,
}

/// A part of a text shown as a label.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerTextMark {
    pub line: u32,
    pub start: u32,
    pub end: u32,
    pub label: String,
}

/// An action to allow or decline.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerApproval {
    pub title: String,
    pub app_name: Option<String>,
    pub text: String,
    pub language: Option<String>,
    pub marks: Vec<ComposerTextMark>,
    pub patch: Option<String>,
    pub reason: Option<String>,
    pub why_asked: Option<String>,
    pub options: Vec<ComposerApprovalOption>,
    pub supports_feedback: bool,
}

impl From<logic::Approval> for ComposerApproval {
    fn from(approval: logic::Approval) -> Self {
        let options = approval.options.into_iter();
        let marks = approval.text.marks.into_iter();
        Self {
            title: approval.title.to_owned(),
            app_name: approval.app_name,
            text: approval.text.text,
            language: approval.language.map(str::to_owned),
            marks: marks
                .map(|mark| ComposerTextMark {
                    line: small(mark.line),
                    start: small(mark.start),
                    end: small(mark.end),
                    label: mark.label,
                })
                .collect(),
            patch: approval.patch,
            reason: approval.reason,
            why_asked: approval.why_asked.map(str::to_owned),
            options: options
                .map(|option| ComposerApprovalOption {
                    decision: option.decision.into(),
                    label: option.label,
                    warning: option.warning,
                })
                .collect(),
            supports_feedback: approval.supports_feedback,
        }
    }
}

/// An answer a question offers.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerQuestionChoice {
    pub label: String,
    pub description: String,
    pub value: String,
    pub preview: Option<String>,
}

/// One question.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<ComposerQuestionChoice>,
    pub multi_select: bool,
    pub min_selections: Option<f64>,
    pub allow_custom_answer: bool,
    pub required: Option<bool>,
}

impl From<logic::Question> for ComposerQuestion {
    fn from(question: logic::Question) -> Self {
        let options = question.options.into_iter();
        Self {
            id: question.id,
            header: question.header,
            question: question.question,
            options: options
                .map(|choice| ComposerQuestionChoice {
                    label: choice.label,
                    description: choice.description,
                    value: choice.value,
                    preview: choice.preview,
                })
                .collect(),
            multi_select: question.multi_select,
            min_selections: question.min_selections.map(count),
            allow_custom_answer: question.allow_custom_answer,
            required: question.required,
        }
    }
}

/// Questions asked together.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerQuestionSet {
    pub questions: Vec<ComposerQuestion>,
    pub dismissible: bool,
}

/// A plan to agree to.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerProposedPlan {
    pub title: String,
    pub markdown: String,
}

/// One value of a secret.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerSecretField {
    pub name: String,
    pub label: String,
    pub placeholder: Option<String>,
    pub secret: bool,
    pub optional: bool,
}

/// A secret the agent asks for.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerSecretAsk {
    pub label: String,
    pub reason: String,
    pub url: Option<String>,
    pub fields: Vec<ComposerSecretField>,
    pub to_file: bool,
}

impl From<logic::SecretAsk> for ComposerSecretAsk {
    fn from(secret: logic::SecretAsk) -> Self {
        let fields = secret.fields.into_iter();
        Self {
            label: secret.label,
            reason: secret.reason,
            url: secret.url,
            fields: fields
                .map(|field| ComposerSecretField {
                    name: field.name,
                    label: field.label,
                    placeholder: field.placeholder,
                    secret: field.secret,
                    optional: field.optional,
                })
                .collect(),
            to_file: secret.to_file,
        }
    }
}

/// A project on another machine.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerHandoffProject {
    pub id: String,
    pub title: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerHandoffAccount {
    pub project_id: Option<String>,
    pub instance_id: String,
    pub label: String,
    pub model: String,
    pub suggested: bool,
    pub problem: Option<String>,
    pub selection: String,
}

/// A machine a chat can move to.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerHandoffPlace {
    pub environment_id: String,
    pub label: String,
    pub problem: Option<String>,
    pub projects: Vec<ComposerHandoffProject>,
    pub accounts: Vec<ComposerHandoffAccount>,
    /// It only lacks the project, which can be added to this server of the app.
    pub add_to: Option<String>,
}

/// The server of this app with that environment, while it is connected.
fn connected(environment: &str) -> Option<String> {
    let servers = live::client()?.servers();
    let server = servers.iter().find(|server| {
        let config = server.config.as_ref();
        server.connection.phase == Phase::Connected
            && config.is_some_and(|it| it.environment.environment_id.as_str() == environment)
    })?;
    Some(server.key.to_string())
}

impl From<logic::HandoffPlace> for ComposerHandoffPlace {
    fn from(place: logic::HandoffPlace) -> Self {
        let add_to = place.lacks_project.then(|| connected(&place.environment));
        let projects = place.projects.into_iter();
        Self {
            add_to: add_to.flatten(),
            environment_id: place.environment,
            label: place.label,
            problem: place.problem,
            accounts: place
                .accounts
                .into_iter()
                .map(|account| ComposerHandoffAccount {
                    project_id: account.project_id,
                    instance_id: account.instance_id,
                    label: account.label,
                    model: account.model,
                    suggested: account.suggested,
                    problem: account.problem,
                    selection: account.selection,
                })
                .collect(),
            projects: projects
                .map(|project| ComposerHandoffProject {
                    id: project.id,
                    title: project.title,
                    path: project.path,
                })
                .collect(),
        }
    }
}

/// The agent wants to go on elsewhere.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerHandoffAsk {
    pub checking: bool,
    /// Null while the machines are being asked.
    pub places: Option<Vec<ComposerHandoffPlace>>,
    pub preview: Option<ComposerHandoffPreview>,
    pub proposed: Option<String>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerHandoffPreview {
    pub estimate: String,
    pub included: String,
    pub paths: String,
    pub omissions: String,
    pub revision: String,
}

impl From<Option<logic::HandoffReview>> for ComposerHandoffAsk {
    fn from(review: Option<logic::HandoffReview>) -> Self {
        let ready = review.is_some();
        let review = review.unwrap_or_default();
        Self {
            checking: review.checking,
            places: ready.then(|| all(review.places)),
            proposed: review.proposed,
            problem: review.problem,
            preview: review.preview.map(|preview| ComposerHandoffPreview {
                estimate: preview.estimate,
                included: preview.included,
                paths: preview.paths,
                omissions: preview.omissions,
                revision: preview.revision,
            }),
        }
    }
}

/// One thing the agent waits for. Exactly one of the parts after `problem` is set.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerRequest {
    pub id: String,
    pub chat: ComposerChat,
    pub from: Option<String>,
    pub problem: Option<String>,
    pub approval: Option<ComposerApproval>,
    pub question: Option<ComposerQuestionSet>,
    pub plan: Option<ComposerProposedPlan>,
    pub secret: Option<ComposerSecretAsk>,
    pub handoff: Option<ComposerHandoffAsk>,
}

impl ComposerRequest {
    pub fn new(server: &str, request: logic::AgentRequest) -> Self {
        let mut made = Self {
            id: request.id.to_string(),
            chat: ComposerChat {
                server: server.to_owned(),
                thread: request.chat.to_string(),
            },
            from: request.from,
            problem: request.problem.map(str::to_owned),
            approval: None,
            question: None,
            plan: None,
            secret: None,
            handoff: None,
        };
        match request.ask {
            logic::Ask::Approval(approval) => made.approval = Some(approval.into()),
            logic::Ask::Question(questions) => {
                made.question = Some(ComposerQuestionSet {
                    questions: all(questions.questions),
                    dismissible: questions.dismissible,
                });
            }
            logic::Ask::Plan(plan) => {
                made.plan = Some(ComposerProposedPlan {
                    title: plan.title,
                    markdown: plan.markdown,
                });
            }
            logic::Ask::Secret(secret) => made.secret = Some(secret.into()),
            logic::Ask::Handoff(places) => {
                made.handoff = Some(ComposerHandoffAsk::from(places.map(|review| *review)));
            }
        }
        made
    }
}

/// The character that opened a list of suggestions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerSuggestionMarker {
    #[prop(rename = "@")]
    Mention,
    #[prop(rename = "$")]
    Skill,
    #[prop(rename = "/")]
    Command,
}

impl From<ComposerSuggestionMarker> for logic::Marker {
    fn from(marker: ComposerSuggestionMarker) -> Self {
        match marker {
            ComposerSuggestionMarker::Mention => Self::Mention,
            ComposerSuggestionMarker::Skill => Self::Skill,
            ComposerSuggestionMarker::Command => Self::Command,
        }
    }
}

/// What a suggestion is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerSuggestionKind {
    File,
    Folder,
    Thread,
    Model,
    Skill,
    Command,
    App,
}

/// What the app does instead of inserting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerSuggestionAction {
    Model,
    Side,
    Fork,
    Clear,
    Secret,
    Limits,
}

/// Something that can be put into the text.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerSuggestion {
    pub id: String,
    pub kind: ComposerSuggestionKind,
    pub label: String,
    pub detail: Option<String>,
    pub badge: Option<String>,
    pub insert: String,
    pub action: Option<ComposerSuggestionAction>,
    pub disabled: Option<String>,
}

impl From<logic::Suggestion> for ComposerSuggestion {
    fn from(suggestion: logic::Suggestion) -> Self {
        Self {
            id: suggestion.id,
            kind: match suggestion.kind {
                logic::SuggestionKind::File => ComposerSuggestionKind::File,
                logic::SuggestionKind::Folder => ComposerSuggestionKind::Folder,
                logic::SuggestionKind::Thread => ComposerSuggestionKind::Thread,
                logic::SuggestionKind::Model => ComposerSuggestionKind::Model,
                logic::SuggestionKind::Skill => ComposerSuggestionKind::Skill,
                logic::SuggestionKind::Command => ComposerSuggestionKind::Command,
                logic::SuggestionKind::App => ComposerSuggestionKind::App,
            },
            label: suggestion.label,
            detail: suggestion.detail,
            badge: suggestion.badge,
            insert: suggestion.insert,
            action: suggestion.action.map(|action| match action {
                logic::AppAction::Model => ComposerSuggestionAction::Model,
                logic::AppAction::Side => ComposerSuggestionAction::Side,
                logic::AppAction::Fork => ComposerSuggestionAction::Fork,
                logic::AppAction::Clear => ComposerSuggestionAction::Clear,
                logic::AppAction::Secret => ComposerSuggestionAction::Secret,
                logic::AppAction::Limits => ComposerSuggestionAction::Limits,
            }),
            disabled: suggestion.disabled.map(str::to_owned),
        }
    }
}

/// How a message reaches an agent that runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerDelivery {
    Auto,
    Queue,
    Steer,
}

/// Whether a new chat gets a worktree of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComposerWorkspaceMode {
    Local,
    Worktree,
}

/// Where a new chat works.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerWorkspace {
    pub mode: ComposerWorkspaceMode,
    pub branch: Option<String>,
    pub worktree_path: Option<String>,
    pub start_from_origin: bool,
    /// Of a project with several: the folders that get a worktree. Null: the server decides.
    pub repositories: Option<Vec<String>>,
    /// Of a project that is no repository but holds some: the branch each starts from, where it
    /// has it.
    pub repositories_branch: Option<String>,
}

/// The thread group that a new chat starts in.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerGroup {
    pub id: String,
    pub name: String,
    pub icon: Option<SidebarMark>,
}

impl ComposerGroup {
    /// As the server keeps it.
    pub fn chosen(self) -> Result<contracts::ThreadGroup, String> {
        Ok(contracts::ThreadGroup {
            icon: self.icon.map(|icon| icon.chosen()).transpose()?,
            id: self.id,
            name: self.name,
        })
    }
}

/// What a crashed or interrupted send needs to restore in the field.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerRecovery {
    pub id: String,
    pub text: String,
    pub contexts: JsonValue,
    pub models: Vec<ComposerModelSelection>,
    pub restored: bool,
    pub arrived: bool,
    pub missing_files: bool,
    pub deferred: bool,
    pub fresh_context: bool,
}

/// A message as it stands in the composer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerMessage {
    /// Only a queued message carries a previously confirmed attempt id.
    pub resume: Option<String>,
    pub text: String,
    pub attachments: Vec<String>,
    pub selection: Option<ComposerModelSelection>,
    pub runtime_mode: ComposerRuntimeMode,
    pub interaction_mode: ComposerInteractionMode,
    pub delivery: ComposerDelivery,
    pub fresh_context: bool,
    pub compact_first: bool,
    /// It was sent while the server could not be reached.
    pub was_away: bool,
    /// The records of `shell/contexts.ts`.
    pub contexts: JsonValue,
    pub workspace: Option<ComposerWorkspace>,
    pub group: Option<ComposerGroup>,
}

/// The files of an answer: those of the text `slot`.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerAnswerFiles {
    pub question: String,
    pub slot: String,
}

/// A waiting message as the user edits it.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerQueuedEdit {
    pub text: String,
    /// The records of `shell/contexts.ts`.
    pub contexts: JsonValue,
    /// Null when it keeps the model it waits with.
    pub selection: Option<ComposerModelSelection>,
    /// Null when it keeps the modes it waits with, or the server knows only those of the chat.
    pub modes: Option<ComposerModes>,
}

/// The live associations to publish after saving a draft handover.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerMovedIds {
    pub source: Option<String>,
    pub destination: Option<String>,
}

/// A pending restore, acknowledged after its draft has been saved.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerRestoredPrompt {
    pub generation: String,
    pub text: String,
    pub missing: Vec<String>,
    pub files: u32,
}

/// A message put aside.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerStashed {
    pub id: String,
    pub snippet: String,
    pub files: u32,
    pub at: f64,
}

impl From<&logic::Stashed> for ComposerStashed {
    fn from(stashed: &logic::Stashed) -> Self {
        Self {
            id: stashed.id.to_string(),
            snippet: stashed.snippet(),
            files: small(stashed.files.len()),
            at: millis(stashed.at),
        }
    }
}

/// A machine a new chat can start on.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerMachine {
    pub server: String,
    pub label: String,
    pub connected: bool,
    pub project_id: Option<String>,
}

impl From<logic::Machine> for ComposerMachine {
    fn from(machine: logic::Machine) -> Self {
        Self {
            server: machine.server.to_string(),
            label: machine.label,
            connected: machine.connected,
            project_id: machine.project.map(|project| project.to_string()),
        }
    }
}

/// Where something is written: a chat, or the new chat of a project.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComposerPlace {
    pub server: String,
    pub thread: Option<String>,
    pub project: Option<String>,
}

/// The window of another program that a picture shows.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerWindow {
    pub app: String,
    pub title: String,
    /// ISO time.
    pub taken_at: String,
}

/// A file to attach: one of this computer by its path, or bytes under a name.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComposerFile {
    pub path: Option<String>,
    pub name: String,
    pub bytes: Option<Vec<u8>>,
    pub window: Option<ComposerWindow>,
}
