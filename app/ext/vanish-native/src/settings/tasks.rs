//! Prompts that agents run on a schedule, or when another program calls an address. The rules and
//! the words are in `vanish_client::settings::tasks`.

use std::cell::RefCell;

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use nsh_core::JsonValue;
use nsh_core::prelude::*;
use vanish_client::contracts::{
    Empty, ModelSelection, ProviderInstanceId, ProviderOptionSelection,
    ProviderOptionSelectionValue as OptionValue, ProviderOptionSelections, ScheduledTask,
    ScheduledTaskDeleteInput, ScheduledTaskGetWebhookDeliveryInput, ScheduledTaskId,
    ScheduledTaskListResult, ScheduledTaskListWebhookDeliveriesInput, ScheduledTaskSetEnabledInput,
    ScheduledTaskThreadMode as ThreadMode, ScheduledTaskWebhookDeliveryId, VcsListRefsInput,
    methods,
};
use vanish_client::settings::tasks::{self, Clock, Draft, Known, Saved};
use vanish_client::{Client, FeedEvent, ServerSnapshot};

use super::area::{self, Area, At};
use crate::live;

/// Half a year in milliseconds: two zones that agree now and then agree in summer and in winter.
const HALF_YEAR: i64 = 182 * 86_400_000;

/// What became of a task's last run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum TaskRunState {
    /// It has not run yet.
    #[default]
    Never,
    /// It waits for its thread to be free.
    Queued,
    /// The agent works on it.
    Running,
    /// The agent finished.
    Succeeded,
    /// It could not run or broke off; the row has the reason.
    Failed,
}

impl From<tasks::Run> for TaskRunState {
    fn from(run: tasks::Run) -> Self {
        match run {
            tasks::Run::Never => Self::Never,
            tasks::Run::Queued => Self::Queued,
            tasks::Run::Running => Self::Running,
            tasks::Run::Succeeded => Self::Succeeded,
            tasks::Run::Failed => Self::Failed,
        }
    }
}

/// A thread that a task belongs to.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TaskChat {
    /// Its id on the task's server.
    pub thread: String,
    /// Its name, or "Older thread" when the app does not hold it.
    pub title: String,
}

impl From<tasks::Chat> for TaskChat {
    fn from(chat: tasks::Chat) -> Self {
        Self {
            thread: chat.thread,
            title: chat.title,
        }
    }
}

/// A task as the list shows it.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TaskRow {
    /// Its id on the server.
    pub id: String,
    /// Its name.
    pub title: String,
    /// The beginning of what the agent is told; the form has all of it.
    pub prompt: String,
    /// False while it is paused.
    pub enabled: bool,
    /// The id of the project it works in.
    pub project: String,
    /// That project's name.
    pub project_title: String,
    /// "Weekdays at 09:30".
    pub schedule: String,
    /// Requests start it, not the clock.
    pub webhook: bool,
    /// The next run in epoch milliseconds.
    pub next: Option<f64>,
    /// What became of the last run.
    pub run: TaskRunState,
    /// Why the last run failed, or why the task may not run.
    pub error: Option<String>,
    /// The thread that every run goes to.
    pub chat: Option<TaskChat>,
    /// The thread whose agent made the task.
    pub made_in: Option<TaskChat>,
    /// The address other programs call, once the task is saved.
    pub address: Option<String>,
    /// From where the address works.
    pub address_note: Option<String>,
}

impl From<tasks::Row> for TaskRow {
    fn from(row: tasks::Row) -> Self {
        Self {
            id: row.id,
            title: row.title,
            prompt: row.prompt,
            enabled: row.enabled,
            project: row.project,
            project_title: row.project_title,
            schedule: row.schedule,
            webhook: row.webhook,
            next: row.next.map(number),
            run: row.run.into(),
            error: row.error,
            chat: row.chat.map(TaskChat::from),
            made_in: row.made_in.map(TaskChat::from),
            address: row.address,
            address_note: row.address_note,
        }
    }
}

/// The tasks of a server.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TaskList {
    /// In the server's order, the newest first.
    pub tasks: Vec<TaskRow>,
    /// What the server's time is called, when it is not the time of this computer.
    pub zone: Option<String>,
    /// Why the list could not be read.
    pub error: Option<String>,
}

/// What starts a task.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum ScheduleKind {
    /// A time on certain days of the week, on the server's clock.
    #[default]
    Time,
    /// One day and time, on this computer's clock.
    Once,
    /// A number of minutes after the last start.
    Interval,
    /// A request to the task's address.
    Webhook,
}

impl From<tasks::Kind> for ScheduleKind {
    fn from(kind: tasks::Kind) -> Self {
        match kind {
            tasks::Kind::Time => Self::Time,
            tasks::Kind::Once => Self::Once,
            tasks::Kind::Interval => Self::Interval,
            tasks::Kind::Webhook => Self::Webhook,
        }
    }
}

impl From<ScheduleKind> for tasks::Kind {
    fn from(kind: ScheduleKind) -> Self {
        match kind {
            ScheduleKind::Time => Self::Time,
            ScheduleKind::Once => Self::Once,
            ScheduleKind::Interval => Self::Interval,
            ScheduleKind::Webhook => Self::Webhook,
        }
    }
}

/// Where the runs of a task show up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum TaskThread {
    /// Each run is a thread of its own.
    #[default]
    New,
    /// One thread, whose conversation goes on.
    Continue,
    /// One thread, where the agent starts each run without the conversation so far.
    Fresh,
}

impl From<ThreadMode> for TaskThread {
    fn from(mode: ThreadMode) -> Self {
        match mode {
            ThreadMode::NewThread => Self::New,
            ThreadMode::Continue => Self::Continue,
            ThreadMode::FreshSession => Self::Fresh,
        }
    }
}

impl From<TaskThread> for ThreadMode {
    fn from(thread: TaskThread) -> Self {
        match thread {
            TaskThread::New => Self::NewThread,
            TaskThread::Continue => Self::Continue,
            TaskThread::Fresh => Self::FreshSession,
        }
    }
}

/// Where a run works.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum TaskPlace {
    /// A new worktree of the project.
    #[default]
    Worktree,
    /// The project's own folder.
    Root,
    /// A folder that exists already.
    Checkout,
}

impl From<tasks::Place> for TaskPlace {
    fn from(place: tasks::Place) -> Self {
        match place {
            tasks::Place::Worktree => Self::Worktree,
            tasks::Place::Root => Self::Root,
            tasks::Place::Checkout => Self::Checkout,
        }
    }
}

impl From<TaskPlace> for tasks::Place {
    fn from(place: TaskPlace) -> Self {
        match place {
            TaskPlace::Worktree => Self::Worktree,
            TaskPlace::Root => Self::Root,
            TaskPlace::Checkout => Self::Checkout,
        }
    }
}

/// How a filter compares.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum FilterRule {
    /// The request holds exactly the value.
    #[default]
    Equals,
    /// It holds something else, or nothing.
    NotEquals,
    /// It holds one of several values.
    In,
    /// What it holds begins with the value.
    StartsWith,
    /// It holds anything at all.
    Exists,
}

impl From<tasks::Rule> for FilterRule {
    fn from(rule: tasks::Rule) -> Self {
        match rule {
            tasks::Rule::Equals => Self::Equals,
            tasks::Rule::NotEquals => Self::NotEquals,
            tasks::Rule::In => Self::In,
            tasks::Rule::StartsWith => Self::StartsWith,
            tasks::Rule::Exists => Self::Exists,
        }
    }
}

impl From<FilterRule> for tasks::Rule {
    fn from(rule: FilterRule) -> Self {
        match rule {
            FilterRule::Equals => Self::Equals,
            FilterRule::NotEquals => Self::NotEquals,
            FilterRule::In => Self::In,
            FilterRule::StartsWith => Self::StartsWith,
            FilterRule::Exists => Self::Exists,
        }
    }
}

/// What a request must hold for the task to run.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WebhookFilter {
    /// Such as `body.action`.
    pub path: String,
    /// How what stands there is compared.
    pub rule: FilterRule,
    /// Several, separated by commas, for "in"; unused for "exists".
    pub value: String,
}

/// Something chosen for a model, such as its effort.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TaskModelOption {
    /// The option's name in the provider's list.
    pub id: String,
    /// A text, or true or false.
    pub value: JsonValue,
}

/// The model that runs a task.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TaskModel {
    /// The account it runs with.
    pub instance_id: String,
    /// The model's name for the provider.
    pub model: String,
    /// What was chosen for it; the rest is the model's default.
    pub options: Option<Vec<TaskModelOption>>,
}

impl From<ModelSelection> for TaskModel {
    fn from(selection: ModelSelection) -> Self {
        let option = |option: ProviderOptionSelection| TaskModelOption {
            id: option.id,
            value: match option.value {
                OptionValue::Text(text) => JsonValue::String(text),
                OptionValue::Flag(flag) => JsonValue::Bool(flag),
            },
        };
        Self {
            instance_id: selection.instance_id.into_string(),
            model: selection.model,
            options: selection
                .options
                .map(|options| options.0.into_iter().map(option).collect()),
        }
    }
}

impl TaskModel {
    /// None without an account: the project's default model is used then.
    fn selection(self) -> Option<ModelSelection> {
        let options: Vec<ProviderOptionSelection> = self
            .options
            .into_iter()
            .flatten()
            .filter_map(|option| {
                let value = match option.value {
                    JsonValue::String(text) => OptionValue::Text(text),
                    JsonValue::Bool(flag) => OptionValue::Flag(flag),
                    _ => return None,
                };
                Some(ProviderOptionSelection {
                    id: option.id,
                    value,
                })
            })
            .collect();
        Some(ModelSelection {
            instance_id: ProviderInstanceId::new(self.instance_id).ok()?,
            model: self.model,
            options: (!options.is_empty()).then_some(ProviderOptionSelections(options)),
        })
    }
}

/// What the form holds, as it was typed. It has no `Debug`, because of the secret.
#[derive(Clone, Default, PartialEq, JsObject)]
pub struct TaskDraft {
    /// Null for a new task.
    pub id: Option<String>,
    /// The task's name.
    pub title: String,
    /// What the agent is told.
    pub prompt: String,
    /// False keeps it saved without running it.
    pub enabled: bool,
    /// Which of the next fields count.
    pub kind: ScheduleKind,
    /// For "interval".
    pub minutes: String,
    /// `09:30`, for "time" and "once".
    pub time: String,
    /// `2026-11-02`, for "once".
    pub date: String,
    /// For "time"; 0 is Sunday.
    pub weekdays: Vec<u32>,
    /// The project's id.
    pub project: String,
    /// The thread that all runs go to. Empty: the first run starts it.
    pub chat: String,
    /// Whether runs share a thread.
    pub thread: TaskThread,
    /// The prompt goes into the turn that runs, instead of waiting for its end.
    pub steer: bool,
    /// Where a run works.
    pub place: TaskPlace,
    /// What a new worktree starts from. Empty: the project's default branch.
    pub branch: String,
    /// Fetch that branch from origin first.
    pub from_origin: bool,
    /// The folder, for "checkout".
    pub checkout: String,
    /// Null: the project's default model.
    pub model: Option<TaskModel>,
    /// A shell command that must end with 0 before the agent starts.
    pub gate: String,
    /// Requests need a signature.
    pub signed: bool,
    /// The header that carries it.
    pub signature_header: String,
    /// What stands before it in the header.
    pub signature_prefix: String,
    /// `hex` or `base64`.
    pub signature_encoding: String,
    /// Only what was typed: the saved one never leaves the server.
    pub secret: String,
    /// The server has one.
    pub secret_saved: bool,
    /// What tells a repeated request, such as `{{headers.id}}`.
    pub repeat_key: String,
    /// What requests that share a run have in common.
    pub join_key: String,
    /// How long to wait for more of them.
    pub join_seconds: String,
    /// All of them must match.
    pub filters: Vec<WebhookFilter>,
}

impl From<Draft> for TaskDraft {
    fn from(draft: Draft) -> Self {
        let filter = |filter: tasks::Filter| WebhookFilter {
            path: filter.path,
            rule: filter.rule.into(),
            value: filter.value,
        };
        Self {
            id: draft.id,
            title: draft.title,
            prompt: draft.prompt,
            enabled: draft.enabled,
            kind: draft.kind.into(),
            minutes: draft.minutes,
            time: draft.time,
            date: draft.date,
            weekdays: draft.weekdays,
            project: draft.project,
            chat: draft.chat,
            thread: draft.thread.into(),
            steer: draft.steer,
            place: draft.place.into(),
            branch: draft.branch,
            from_origin: draft.from_origin,
            checkout: draft.checkout,
            model: draft.model.map(TaskModel::from),
            gate: draft.gate,
            signed: draft.signed,
            signature_header: draft.signature_header,
            signature_prefix: draft.signature_prefix,
            signature_encoding: draft.signature_encoding,
            secret: draft.secret,
            secret_saved: draft.secret_saved,
            repeat_key: draft.repeat_key,
            join_key: draft.join_key,
            join_seconds: draft.join_seconds,
            filters: draft.filters.into_iter().map(filter).collect(),
        }
    }
}

impl From<TaskDraft> for Draft {
    fn from(draft: TaskDraft) -> Self {
        let filter = |filter: WebhookFilter| tasks::Filter {
            path: filter.path,
            rule: filter.rule.into(),
            value: filter.value,
        };
        Self {
            id: draft.id,
            title: draft.title,
            prompt: draft.prompt,
            enabled: draft.enabled,
            kind: draft.kind.into(),
            minutes: draft.minutes,
            time: draft.time,
            date: draft.date,
            weekdays: draft.weekdays,
            project: draft.project,
            chat: draft.chat,
            thread: draft.thread.into(),
            steer: draft.steer,
            place: draft.place.into(),
            branch: draft.branch,
            from_origin: draft.from_origin,
            checkout: draft.checkout,
            model: draft.model.and_then(TaskModel::selection),
            gate: draft.gate,
            signed: draft.signed,
            signature_header: draft.signature_header,
            signature_prefix: draft.signature_prefix,
            signature_encoding: draft.signature_encoding,
            secret: draft.secret,
            secret_saved: draft.secret_saved,
            repeat_key: draft.repeat_key,
            join_key: draft.join_key,
            join_seconds: draft.join_seconds,
            filters: draft.filters.into_iter().map(filter).collect(),
        }
    }
}

/// A field of the form.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum TaskField {
    /// The task's name.
    #[default]
    Title,
    /// What the agent is told.
    Prompt,
    /// Where it works.
    Project,
    /// Who works.
    Model,
    /// The time, and the day for "once".
    Time,
    /// The length of the interval.
    Minutes,
    /// The path of the folder.
    Checkout,
    /// The header or the secret.
    Signature,
    /// What tells a repeated request.
    RepeatKey,
    /// What joined requests have in common.
    JoinKey,
    /// How long to join them.
    JoinSeconds,
    /// One of the filters; the problem's index says which.
    Filter,
}

impl From<tasks::Field> for TaskField {
    fn from(field: tasks::Field) -> Self {
        match field {
            tasks::Field::Title => Self::Title,
            tasks::Field::Prompt => Self::Prompt,
            tasks::Field::Project => Self::Project,
            tasks::Field::Model => Self::Model,
            tasks::Field::Time => Self::Time,
            tasks::Field::Minutes => Self::Minutes,
            tasks::Field::Checkout => Self::Checkout,
            tasks::Field::Signature => Self::Signature,
            tasks::Field::RepeatKey => Self::RepeatKey,
            tasks::Field::JoinKey => Self::JoinKey,
            tasks::Field::JoinSeconds => Self::JoinSeconds,
            tasks::Field::Filter => Self::Filter,
        }
    }
}

/// Why a draft cannot be saved.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TaskProblem {
    /// Where the text belongs.
    pub field: TaskField,
    /// Which filter; 0 for every other field.
    pub index: u32,
    /// What to do about it.
    pub text: String,
}

impl From<tasks::Problem> for TaskProblem {
    fn from(problem: tasks::Problem) -> Self {
        Self {
            field: problem.field.into(),
            index: u32::try_from(problem.index).unwrap_or_default(),
            text: problem.text,
        }
    }
}

/// How good or bad the outcome of a request is, as a badge shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum DeliveryTone {
    /// It started a run.
    Success,
    /// It started none, which can be intended.
    Warning,
    /// It was refused, or its run failed.
    Error,
    /// Neither good nor bad.
    #[default]
    Outline,
}

impl From<tasks::Tone> for DeliveryTone {
    fn from(tone: tasks::Tone) -> Self {
        match tone {
            tasks::Tone::Success => Self::Success,
            tasks::Tone::Warning => Self::Warning,
            tasks::Tone::Error => Self::Error,
            tasks::Tone::Outline => Self::Outline,
        }
    }
}

/// A request that came to a task's address.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct Delivery {
    /// Its id on the server.
    pub id: String,
    /// What became of it: "Ran", "Filtered".
    pub label: String,
    /// How the label is colored.
    pub tone: DeliveryTone,
    /// `POST`.
    pub method: String,
    /// When it came, in epoch milliseconds.
    pub at: f64,
    /// Why it came to that.
    pub note: Option<String>,
}

impl From<tasks::Delivery> for Delivery {
    fn from(delivery: tasks::Delivery) -> Self {
        Self {
            id: delivery.id,
            label: delivery.label,
            tone: delivery.tone.into(),
            method: delivery.method,
            at: number(delivery.at),
            note: delivery.note,
        }
    }
}

/// All that the server keeps of a request.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct DeliveryDetail {
    /// What became of it: "Ran", "Filtered".
    pub label: String,
    /// How the label is colored.
    pub tone: DeliveryTone,
    /// `POST`.
    pub method: String,
    /// When it came, in epoch milliseconds.
    pub at: f64,
    /// Its signature was right.
    pub verified: bool,
    /// Why it did not run.
    pub error: Option<String>,
    /// What `prompt` is.
    pub prompt_title: String,
    /// What the agent was told, or why it was told nothing.
    pub prompt: String,
    /// The names in the prompt that the request had no value for.
    pub missing: String,
    /// One in each line.
    pub headers: String,
    /// The part of the address after the question mark.
    pub query: String,
    /// The server keeps the beginning of a long one.
    pub body: String,
    /// The body was longer.
    pub body_cut: bool,
}

impl From<tasks::Detail> for DeliveryDetail {
    fn from(detail: tasks::Detail) -> Self {
        Self {
            label: detail.label,
            tone: detail.tone.into(),
            method: detail.method,
            at: number(detail.at),
            verified: detail.verified,
            error: detail.error,
            prompt_title: detail.prompt_title,
            prompt: detail.prompt,
            missing: detail.missing,
            headers: detail.headers,
            query: detail.query,
            body: detail.body,
            body_cut: detail.body_cut,
        }
    }
}

/// Epoch milliseconds are far below what a JavaScript number holds exactly.
#[allow(clippy::cast_precision_loss)]
fn number(at: i64) -> f64 {
    at as f64
}

/// The clock of this computer, and the zone of the server.
struct Wall {
    here: TimeZone,
    server: Option<TimeZone>,
}

impl Wall {
    fn new(server: Option<&str>) -> Self {
        Self {
            here: TimeZone::system(),
            server: server.and_then(|name| TimeZone::get(name).ok()),
        }
    }
}

impl Clock for Wall {
    fn show(&self, at: i64) -> Option<(String, String)> {
        let shown = self.here.to_datetime(Timestamp::from_millisecond(at).ok()?);
        Some((
            shown.strftime("%Y-%m-%d").to_string(),
            shown.strftime("%H:%M").to_string(),
        ))
    }

    fn instants(&self, date: &str, time: &str) -> Vec<i64> {
        let Ok(wanted) = format!("{date}T{time}").parse::<DateTime>() else {
            return Vec::new();
        };
        let around = self.here.to_ambiguous_timestamp(wanted);
        let mut found: Vec<i64> = [around.earlier(), around.later()]
            .into_iter()
            .flatten()
            // In a skipped hour these are times before and after it.
            .filter(|at| self.here.to_datetime(*at) == wanted)
            .map(Timestamp::as_millisecond)
            .collect();
        found.dedup();
        found
    }

    fn server_zone(&self, at: i64) -> Option<String> {
        let server = self.server.as_ref()?;
        let same = |at: i64| {
            Timestamp::from_millisecond(at)
                .is_ok_and(|at| server.to_datetime(at) == self.here.to_datetime(at))
        };
        if same(at) && same(at.saturating_add(HALF_YEAR)) {
            return None;
        }
        let there = Timestamp::from_millisecond(at).ok()?;
        let there = there.to_zoned_datetime(server.clone());
        let name = there.strftime("%Z").to_string();
        // Many zones have no name, only their distance.
        Some(if name.starts_with(['+', '-']) {
            format!("UTC{name}")
        } else {
            name
        })
    }
}

#[derive(Default)]
struct Held {
    list: Option<ScheduledTaskListResult>,
    error: Option<String>,
}

impl Held {
    fn task(&self, id: &str) -> Option<&ScheduledTask> {
        let list = self.list.as_ref()?;
        list.tasks.iter().find(|task| task.id.as_str() == id)
    }
}

thread_local! {
    static TASKS: Area<Held, Option<TaskList>> = Area::new(
        |changes| {
            changes.projects
                || changes.config
                || changes.chats_reset
                || !changes.chats.is_empty()
                || !changes.chats_removed.is_empty()
        },
        |client, at| {
            vec![area::source::<methods::ScheduledTasksSubscribe, Held>(
                client,
                &at.server,
                &Empty {},
                hold,
            )]
        },
        view,
    );
    /// The saved task in the form as it was when the form opened, so that saving sends only what
    /// was edited.
    static OPENED: RefCell<Option<(At, ScheduledTask)>> = const { RefCell::new(None) };
}

fn hold(held: &mut Held, event: FeedEvent<ScheduledTaskListResult>) {
    match event {
        FeedEvent::Value(list) => {
            held.list = Some(list);
            held.error = None;
        }
        // The whole list follows; until then the old one stands.
        FeedEvent::Restarted => {}
        FeedEvent::Failed(error) => held.error = Some(error.to_string()),
    }
}

fn view(client: &Client, at: &At, held: &Held) -> Option<TaskList> {
    if held.list.is_none() && held.error.is_none() {
        return None;
    }
    let server = client.server(&at.server)?;
    let list = held.list.as_ref();
    let wall = Wall::new(list.and_then(|list| list.time_zone.as_deref()));
    let rows = list.map_or_else(Vec::new, |list| {
        let known = Known::from(&*server);
        tasks::rows(&list.tasks, known, &wall, base(&server))
    });
    Some(TaskList {
        tasks: rows.into_iter().map(TaskRow::from).collect(),
        zone: wall.server_zone(Timestamp::now().as_millisecond()),
        error: held.error.clone(),
    })
}

/// The address other computers reach the server at, when it says one.
fn base(server: &ServerSnapshot) -> Option<&str> {
    let endpoints = server.config.as_deref()?.direct_endpoints.as_ref()?;
    endpoints
        .first()
        .map(|endpoint| endpoint.http_base_url.as_str())
}

/// Subscribes again after a failure, which ends a subscription for good.
fn retry(at: &At) {
    if area::with_state(&TASKS, at, |held| held.error.is_some()) {
        area::again(&TASKS, at);
    }
}

/// Calls `look` with all that a draft of the task `id` is checked against. None without the server.
fn against<R>(
    at: &At,
    id: Option<&str>,
    look: impl FnOnce(Saved<'_>, Known<'_>, &Wall) -> R,
) -> Option<R> {
    let server = live::client()?.server(&at.server)?;
    let found = OPENED.with_borrow(|opened| {
        area::with_state(&TASKS, at, |held| {
            let live = id.and_then(|id| held.task(id));
            let opened = opened
                .as_ref()
                .filter(|(place, task)| place == at && Some(task.id.as_str()) == id)
                .map(|(_, task)| task);
            let saved = Saved {
                opened: opened.or(live),
                live,
            };
            look(saved, Known::from(&*server), &Wall::new(None))
        })
    });
    Some(found)
}

/// The branch that new worktrees start from when the draft names none.
async fn base_branch(at: &At, draft: &Draft) -> Result<String, String> {
    let folder = || {
        let server = live::client()?.server(&at.server)?;
        let project = server.chats.projects.get(draft.project.as_str())?;
        Some(project.workspace_root.clone())
    };
    let Some(cwd) = tasks::needs_base(draft).then(folder).flatten() else {
        return Ok(tasks::base_branch(&[]));
    };
    let input = VcsListRefsInput {
        cwd,
        query: None,
        cursor: None,
        include_matching_remote_refs: None,
        ref_kind: None,
        refresh: None,
        limit: None,
    };
    let listed =
        live::command(|client| client.call::<methods::VcsListRefs>(at.server.clone(), &input))
            .await
            .map_err(|error| {
                format!("Could not find the project's default branch. Name a base branch. {error}")
            })?;
    Ok(tasks::base_branch(&listed.refs))
}

fn task_id(id: String) -> Result<ScheduledTaskId, String> {
    ScheduledTaskId::new(id).map_err(|error| error.to_string())
}

/// Prompts that agents run on a schedule, or when another program calls an address.
#[module]
pub struct Tasks;

#[module]
impl Tasks {
    /// The tasks of a server; null until they are read. After a failure it asks the server again.
    pub fn now(server: String) -> Option<TaskList> {
        let at = At::server(server);
        retry(&at);
        area::now(&TASKS, &at)
    }

    /// Hears every later list.
    pub fn on_change(
        server: String,
        #[args(list)] listener: Callback<Option<TaskList>>,
    ) -> Stop {
        let at = At::server(server);
        retry(&at);
        area::on_change(&TASKS, at, listener)
    }

    /// The form for a saved task, or for a new one in the project. Null when the server has no
    /// such task.
    pub fn draft(server: String, id: Option<String>, project: Option<String>) -> Option<TaskDraft> {
        let Some(id) = id else {
            OPENED.set(None);
            return Some(tasks::blank_draft(project.as_deref()).into());
        };
        let at = At::server(server);
        let task = area::with_state(&TASKS, &at, |held| held.task(&id).cloned())?;
        let draft = tasks::draft(&task, &Wall::new(None));
        OPENED.set(Some((at, task)));
        Some(draft.into())
    }

    /// The first thing that keeps the draft from being saved.
    pub fn problem(server: String, draft: TaskDraft) -> Option<TaskProblem> {
        let draft = Draft::from(draft);
        against(
            &At::server(server),
            draft.id.as_deref(),
            |saved, known, wall| tasks::problem(&draft, saved, known, wall),
        )
        .flatten()
        .map(TaskProblem::from)
    }

    /// Makes the task or changes the saved one.
    pub async fn save(server: String, draft: TaskDraft) -> Result<(), String> {
        let at = At::server(server);
        let draft = Draft::from(draft);
        let base = base_branch(&at, &draft).await?;
        let input = against(&at, draft.id.as_deref(), |saved, known, wall| {
            tasks::input(&draft, saved, known, wall, &base)
        });
        let input = input.ok_or_else(|| "Not connected to a server.".to_owned())??;
        live::command(|client| {
            client.call::<methods::ScheduledTasksUpsert>(at.server.clone(), &input)
        })
        .await?;
        Ok(())
    }

    /// Pauses a task, or lets it run again.
    pub async fn set_enabled(server: String, id: String, enabled: bool) -> Result<(), String> {
        let input = ScheduledTaskSetEnabledInput {
            id: task_id(id)?,
            enabled,
        };
        let server = At::server(server).server;
        live::command(|client| client.call::<methods::ScheduledTasksSetEnabled>(server, &input))
            .await?;
        Ok(())
    }

    /// Runs a task now, whatever its schedule says.
    pub async fn run(server: String, id: String) -> Result<(), String> {
        let input = ScheduledTaskDeleteInput { id: task_id(id)? };
        let server = At::server(server).server;
        live::command(|client| client.call::<methods::ScheduledTasksRunNow>(server, &input))
            .await?;
        Ok(())
    }

    /// Deletes a task. The threads it made stay.
    pub async fn remove(server: String, id: String) -> Result<(), String> {
        let input = ScheduledTaskDeleteInput { id: task_id(id)? };
        let server = At::server(server).server;
        live::command(|client| client.call::<methods::ScheduledTasksDelete>(server, &input))
            .await?;
        Ok(())
    }

    /// Gives a task another address. The one it had stops working at once.
    pub async fn new_address(server: String, id: String) -> Result<(), String> {
        let input = ScheduledTaskDeleteInput { id: task_id(id)? };
        let server = At::server(server).server;
        live::command(|client| {
            client.call::<methods::ScheduledTasksRotateWebhookToken>(server, &input)
        })
        .await?;
        Ok(())
    }

    /// The newest requests to a task's address.
    pub async fn deliveries(server: String, id: String) -> Result<Vec<Delivery>, String> {
        let input = ScheduledTaskListWebhookDeliveriesInput {
            id: task_id(id)?,
            // Otherwise the server leaves out those that started no run of their own.
            accept_any_outcome: Some(true),
        };
        let server = At::server(server).server;
        let listed = live::command(|client| {
            client.call::<methods::ScheduledTasksListWebhookDeliveries>(server, &input)
        })
        .await?;
        let deliveries = listed.deliveries.iter();
        Ok(deliveries
            .map(|summary| tasks::delivery(summary).into())
            .collect())
    }

    /// One request, with what the agent was told because of it.
    pub async fn delivery(
        server: String,
        id: String,
        delivery: String,
    ) -> Result<DeliveryDetail, String> {
        let delivery_id = ScheduledTaskWebhookDeliveryId::new(delivery);
        let input = ScheduledTaskGetWebhookDeliveryInput {
            id: task_id(id)?,
            delivery_id: delivery_id.map_err(|error| error.to_string())?,
            accept_any_outcome: Some(true),
        };
        let server = At::server(server).server;
        let answer = live::command(|client| {
            client.call::<methods::ScheduledTasksGetWebhookDelivery>(server, &input)
        })
        .await?;
        Ok(tasks::detail(&answer.delivery).into())
    }
}
