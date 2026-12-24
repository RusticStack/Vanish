//! Making a task and changing one: what the form holds, what keeps it from being saved, and the
//! request it becomes.

use serde_json::json;
use vanish_contracts::{
    DateTimeUtc, ModelSelection, OrchestrationV2CreationSource,
    OrchestrationV2ThreadLaunchWorkspaceStrategy as Workspace,
    OrchestrationV2ThreadLaunchWorkspaceStrategyExistingWorktree as ExistingWorktree,
    OrchestrationV2ThreadLaunchWorkspaceStrategyRoot as ProjectFolder,
    OrchestrationV2ThreadLaunchWorkspaceStrategyWorktree as NewWorktree, ProjectId,
    ProviderInteractionMode, RuntimeMode, ScheduledTask, ScheduledTaskId,
    ScheduledTaskSchedule as Schedule, ScheduledTaskScheduleFixedTime as FixedTime,
    ScheduledTaskScheduleOnce as Once, ScheduledTaskScheduleWebhook as SavedWebhook,
    ScheduledTaskScheduleWebhookDedupe as Dedupe, ScheduledTaskSendMode as SendMode,
    ScheduledTaskThreadMode as ThreadMode, ScheduledTaskUpsertInput,
    ScheduledTaskUpsertSchedule as NewSchedule, ScheduledTaskUpsertScheduleInterval as Interval,
    ScheduledTaskUpsertScheduleWebhook as Webhook,
    ScheduledTaskUpsertScheduleWebhookSignature as Signature,
    ScheduledTaskUpsertWebhookFilter as NewFilter, ScheduledTaskWebhookFilter as SavedFilter,
    ScheduledTaskWebhookFilterEqualsOp as Comparison,
    ScheduledTaskWebhookSignatureEncoding as Encoding, ThreadId, VcsRef,
};

use super::{Clock, Known, MINUTE, millis, thread_mode};
use crate::ProjectShell;
use crate::composer::{Selection, default_selection, wire_selection};

/// What the server takes.
const MAX_FILTERS: usize = 16;
/// The largest whole number that JavaScript, and so the protocol, holds exactly.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// What starts a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Time,
    Once,
    Interval,
    Webhook,
}

/// Where a run works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Worktree,
    Root,
    Checkout,
}

/// How a filter compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Equals,
    NotEquals,
    In,
    StartsWith,
    Exists,
}

impl Rule {
    fn wire(self) -> &'static str {
        match self {
            Self::Equals => "equals",
            Self::NotEquals => "notEquals",
            Self::In => "in",
            Self::StartsWith => "startsWith",
            Self::Exists => "exists",
        }
    }
}

/// What a request must hold for the task to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub path: String,
    pub rule: Rule,
    /// Several, separated by commas, for [`Rule::In`].
    pub value: String,
}

/// What the form holds, as it was typed. It has no `Debug`, because of the secret.
#[derive(Clone, PartialEq)]
pub struct Draft {
    /// None for a new task.
    pub id: Option<String>,
    pub title: String,
    pub prompt: String,
    pub enabled: bool,
    pub kind: Kind,
    pub minutes: String,
    pub time: String,
    pub date: String,
    /// 0 is Sunday.
    pub weekdays: Vec<u32>,
    pub project: String,
    /// Empty: the first run starts it.
    pub chat: String,
    pub thread: ThreadMode,
    pub steer: bool,
    pub place: Place,
    /// Empty: the project's default branch.
    pub branch: String,
    pub from_origin: bool,
    pub checkout: String,
    /// None: the project's default.
    pub model: Option<ModelSelection>,
    pub gate: String,
    pub signed: bool,
    pub signature_header: String,
    pub signature_prefix: String,
    pub signature_encoding: String,
    /// Empty keeps the one the server has.
    pub secret: String,
    pub secret_saved: bool,
    pub repeat_key: String,
    pub join_key: String,
    pub join_seconds: String,
    pub filters: Vec<Filter>,
}

/// A task that is changed: as it was when the form opened, and as the server has it now.
#[derive(Clone, Copy, Default)]
pub struct Saved<'a> {
    pub opened: Option<&'a ScheduledTask>,
    pub live: Option<&'a ScheduledTask>,
}

/// A field of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Prompt,
    Project,
    Model,
    Time,
    Minutes,
    Checkout,
    Signature,
    RepeatKey,
    JoinKey,
    JoinSeconds,
    Filter,
}

/// Why a draft cannot be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub field: Field,
    /// Which filter; 0 for every other field.
    pub index: usize,
    pub text: String,
}

impl Problem {
    fn new(field: Field, text: impl Into<String>) -> Self {
        Self {
            field,
            index: 0,
            text: text.into(),
        }
    }
}

/// The form for a new task.
#[must_use]
pub fn blank_draft(project: Option<&str>) -> Draft {
    Draft {
        id: None,
        title: String::new(),
        prompt: String::new(),
        enabled: true,
        kind: Kind::Time,
        minutes: "15".to_owned(),
        time: "09:00".to_owned(),
        date: String::new(),
        weekdays: vec![1, 2, 3, 4, 5],
        project: project.unwrap_or_default().to_owned(),
        chat: String::new(),
        thread: ThreadMode::NewThread,
        steer: false,
        place: Place::Worktree,
        branch: String::new(),
        from_origin: true,
        checkout: String::new(),
        model: None,
        gate: String::new(),
        signed: false,
        signature_header: "x-hub-signature-256".to_owned(),
        signature_prefix: "sha256=".to_owned(),
        signature_encoding: "hex".to_owned(),
        secret: String::new(),
        secret_saved: false,
        repeat_key: String::new(),
        join_key: String::new(),
        join_seconds: String::new(),
        filters: Vec::new(),
    }
}

/// The form for a saved task.
#[must_use]
pub fn draft(task: &ScheduledTask, clock: &dyn Clock) -> Draft {
    let (repeat_key, join_key, join_seconds) = keys(Some(task));
    let mut draft = Draft {
        id: Some(task.id.as_str().to_owned()),
        title: task.title.clone(),
        prompt: task.prompt.clone(),
        enabled: task.enabled,
        weekdays: (0..=6).collect(),
        chat: task
            .thread_id
            .as_ref()
            .map(|thread| thread.as_str().to_owned())
            .unwrap_or_default(),
        thread: thread_mode(task),
        steer: task.send_mode == SendMode::Auto,
        model: Some(task.model_selection.clone()),
        gate: task.gate_script.clone().unwrap_or_default(),
        secret_saved: has_secret(task),
        repeat_key,
        join_key,
        join_seconds,
        filters: filters(Some(task)),
        ..blank_draft(Some(task.project_id.as_str()))
    };
    match &task.schedule {
        Schedule::Interval(interval) => {
            draft.kind = Kind::Interval;
            draft.minutes = minutes(interval.every_ms);
        }
        Schedule::FixedTime(fixed) => {
            // Agents may write 9:05, which a time field does not show.
            draft.time = format!("{:0>5}", fixed.time_of_day);
            let days = fixed.weekdays.iter().flatten();
            let days: Vec<u32> = days.filter_map(|day| u32::try_from(*day).ok()).collect();
            if !days.is_empty() {
                draft.weekdays = days;
            }
        }
        Schedule::Once(once) => {
            draft.kind = Kind::Once;
            if let Some((date, time)) = millis(&once.run_at).and_then(|at| clock.show(at)) {
                draft.date = date;
                draft.time = time;
            }
        }
        Schedule::Webhook(webhook) => {
            draft.kind = Kind::Webhook;
            if let Some(signature) = &webhook.signature {
                draft.signed = true;
                draft.signature_header.clone_from(&signature.header);
                draft.signature_prefix.clone_from(&signature.prefix);
                draft.signature_encoding = signature.encoding.as_str().to_owned();
            }
        }
    }
    match &task.workspace_strategy {
        Workspace::Root(_) => draft.place = Place::Root,
        Workspace::ExistingWorktree(kept) => {
            draft.place = Place::Checkout;
            draft.checkout.clone_from(&kept.worktree_path);
        }
        Workspace::Worktree(kept) => {
            draft.branch.clone_from(&kept.base_ref);
            draft.from_origin = kept.start_from_origin.unwrap_or(false);
        }
    }
    draft
}

/// An interval of an agent need not be whole minutes: "1.5".
#[allow(clippy::cast_precision_loss)]
fn minutes(ms: u64) -> String {
    (ms.max(MINUTE) as f64 / MINUTE as f64).to_string()
}

fn webhook(task: Option<&ScheduledTask>) -> Option<&SavedWebhook> {
    match &task?.schedule {
        Schedule::Webhook(webhook) => Some(webhook),
        _ => None,
    }
}

fn has_secret(task: &ScheduledTask) -> bool {
    task.webhook
        .as_ref()
        .is_some_and(|endpoint| endpoint.has_secret)
}

/// The keys of a repeated request and of requests to join, and how long to join them.
fn keys(task: Option<&ScheduledTask>) -> (String, String, String) {
    let dedupe = webhook(task)
        .and_then(|webhook| webhook.dedupe.clone())
        .unwrap_or_default();
    let seconds = dedupe.coalesce_window_seconds;
    (
        dedupe.replay_key.unwrap_or_default(),
        dedupe.coalesce_key.unwrap_or_default(),
        seconds
            .map(|seconds| seconds.to_string())
            .unwrap_or_default(),
    )
}

fn filters(task: Option<&ScheduledTask>) -> Vec<Filter> {
    webhook(task)
        .and_then(|webhook| webhook.filters.as_ref())
        .into_iter()
        .flatten()
        .map(|filter| match filter {
            SavedFilter::Equals(filter) => Filter {
                path: filter.path.clone(),
                rule: match filter.op {
                    Comparison::Equals => Rule::Equals,
                    Comparison::NotEquals => Rule::NotEquals,
                    Comparison::StartsWith => Rule::StartsWith,
                },
                value: filter.value.clone(),
            },
            // Nothing is lost: a value of such a list cannot hold a comma.
            SavedFilter::In(filter) => Filter {
                path: filter.path.clone(),
                rule: Rule::In,
                value: filter.value.join(", "),
            },
            SavedFilter::Exists(filter) => Filter {
                path: filter.path.clone(),
                rule: Rule::Exists,
                value: String::new(),
            },
        })
        .collect()
}

/// A draft that can be saved, in the server's words.
struct Ready {
    project: ProjectId,
    model: ModelSelection,
    workspace: Workspace,
    schedule: NewSchedule,
}

/// The first thing that keeps a draft from being saved, from the top of the form.
#[must_use]
pub fn problem(
    draft: &Draft,
    saved: Saved<'_>,
    known: Known<'_>,
    clock: &dyn Clock,
) -> Option<Problem> {
    read(draft, saved, known, clock, "main").err()
}

/// The request that saves a draft. `base` is the branch that new worktrees start from when the
/// draft names none, see [`needs_base`].
///
/// # Errors
/// The text of the [`problem`], or an id that cannot be one.
pub fn input(
    draft: &Draft,
    saved: Saved<'_>,
    known: Known<'_>,
    clock: &dyn Clock,
    base: &str,
) -> Result<ScheduledTaskUpsertInput, String> {
    let ready = read(draft, saved, known, clock, base).map_err(|problem| problem.text)?;
    let id = draft.id.as_deref().map(ScheduledTaskId::new).transpose();
    let id = id.map_err(|error| error.to_string())?;
    let chat = draft.chat.trim();
    let bound = draft.thread != ThreadMode::NewThread && !chat.is_empty();
    let thread_id = bound.then(|| ThreadId::new(chat)).transpose();
    let thread_id = thread_id.map_err(|error| error.to_string())?;
    let leaves = thread_id.is_none() && saved.opened.is_some_and(|task| task.thread_id.is_some());
    let send_mode = if draft.steer {
        SendMode::Auto
    } else {
        SendMode::Queue
    };
    let sent_before = saved.opened.map_or(SendMode::Queue, |task| task.send_mode);
    let gate = draft.gate.trim();
    let (runtime_mode, interaction_mode) = match saved.opened {
        Some(task) => (task.runtime_mode, task.interaction_mode),
        None => (RuntimeMode::FullAccess, ProviderInteractionMode::Default),
    };
    Ok(ScheduledTaskUpsertInput {
        require_existing: id.is_some().then_some(true),
        id,
        command_id: None,
        title: draft.title.trim().to_owned(),
        prompt: draft.prompt.trim().to_owned(),
        enabled: draft.enabled,
        schedule: ready.schedule,
        project_id: ready.project,
        thread_id: Some(thread_id),
        unbind_thread: leaves.then_some(true),
        thread_mode: Some(draft.thread),
        // Only what was edited is sent, so a form that stood open keeps a change made elsewhere.
        send_mode: (send_mode != sent_before).then_some(send_mode),
        workspace_strategy: ready.workspace,
        model_selection: ready.model,
        runtime_mode,
        interaction_mode,
        gate_script: Some((!gate.is_empty()).then(|| gate.to_owned())),
        created_by: None,
        creation_source: Some(OrchestrationV2CreationSource::Web),
        created_from: None,
    })
}

/// Whether saving needs the project's default branch.
#[must_use]
pub fn needs_base(draft: &Draft) -> bool {
    draft.place == Place::Worktree && draft.branch.trim().is_empty()
}

/// The branch that new worktrees of a project start from: its default one, else `main` or
/// `master`.
#[must_use]
pub fn base_branch(refs: &[VcsRef]) -> String {
    let named = |name: &str| {
        let remote = format!("origin/{name}");
        refs.iter()
            .find(|branch| branch.name == name || branch.name == remote)
    };
    refs.iter()
        .find(|branch| branch.is_default)
        .or_else(|| named("main"))
        .or_else(|| named("master"))
        .map_or_else(|| "main".to_owned(), |branch| branch.name.clone())
}

/// Checks and converts in one go, so that the two cannot disagree.
fn read(
    draft: &Draft,
    saved: Saved<'_>,
    known: Known<'_>,
    clock: &dyn Clock,
    base: &str,
) -> Result<Ready, Problem> {
    if draft.title.trim().is_empty() {
        return Err(Problem::new(Field::Title, "Give the task a title."));
    }
    let Some(project) = known.projects.get(draft.project.as_str()) else {
        return Err(Problem::new(
            Field::Project,
            "Choose the project it works in.",
        ));
    };
    if draft.prompt.trim().is_empty() {
        return Err(Problem::new(
            Field::Prompt,
            "Write what the agent should do.",
        ));
    }
    Ok(Ready {
        project: project.id.clone(),
        model: model(draft, saved, known, project)?,
        workspace: workspace(draft, saved, base)?,
        schedule: schedule(draft, saved, clock)?,
    })
}

fn model(
    draft: &Draft,
    saved: Saved<'_>,
    known: Known<'_>,
    project: &ProjectShell,
) -> Result<ModelSelection, Problem> {
    let wire = |selection: &Selection| {
        wire_selection(known.config, selection).map_err(|text| Problem::new(Field::Model, text))
    };
    let Some(chosen) = &draft.model else {
        let now = crate::time::now().epoch_millis();
        let default = known
            .config
            .and_then(|config| default_selection(config, Some(project), known.threads, now));
        return match default {
            Some(default) => wire(&default),
            None => Err(Problem::new(Field::Model, "Choose a model.")),
        };
    };
    let kept = saved
        .opened
        .is_some_and(|task| task.model_selection == *chosen);
    // The runs of a thread use the thread's own model, whatever stands here.
    if kept && !draft.chat.is_empty() {
        return Ok(chosen.clone());
    }
    let gone = known.config.is_some_and(|config| {
        let mut accounts = config.providers.iter();
        !accounts.any(|account| account.instance_id == chosen.instance_id)
    });
    if gone {
        let text = "The account of this model is no longer on the server. Choose another model.";
        return Err(Problem::new(Field::Model, text));
    }
    if kept {
        Ok(chosen.clone())
    } else {
        wire(&Selection::read(chosen))
    }
}

fn workspace(draft: &Draft, saved: Saved<'_>, base: &str) -> Result<Workspace, Problem> {
    let (branch, checkout) = (draft.branch.trim(), draft.checkout.trim());
    let opened = saved
        .opened
        .filter(|task| task.project_id.as_str() == draft.project)
        .map(|task| &task.workspace_strategy);
    let unchanged = opened.filter(|kept| match kept {
        Workspace::Root(_) => draft.place == Place::Root,
        Workspace::ExistingWorktree(kept) => {
            draft.place == Place::Checkout && kept.worktree_path == checkout
        }
        Workspace::Worktree(kept) => {
            draft.place == Place::Worktree
                && kept.base_ref == branch
                && kept.start_from_origin.unwrap_or(false) == draft.from_origin
        }
    });
    if let Some(kept) = unchanged {
        // An agent can set more than the form shows, such as the repositories of a task folder.
        return Ok(kept.clone());
    }
    match draft.place {
        Place::Root => Ok(Workspace::Root(ProjectFolder {
            r#type: Default::default(),
            branch: None,
        })),
        Place::Checkout if checkout.is_empty() => Err(Problem::new(
            Field::Checkout,
            "Give the path of the checkout to work in.",
        )),
        Place::Checkout => Ok(Workspace::ExistingWorktree(ExistingWorktree {
            r#type: Default::default(),
            worktree_path: checkout.to_owned(),
            branch: None,
        })),
        Place::Worktree => Ok(Workspace::Worktree(NewWorktree {
            r#type: Default::default(),
            base_ref: if branch.is_empty() { base } else { branch }.to_owned(),
            branch: None,
            start_from_origin: Some(draft.from_origin),
            repositories: None,
            discovered_optional: None,
        })),
    }
}

fn schedule(draft: &Draft, saved: Saved<'_>, clock: &dyn Clock) -> Result<NewSchedule, Problem> {
    match draft.kind {
        Kind::Time => {
            if !is_time(&draft.time) {
                return Err(Problem::new(Field::Time, "Pick a time."));
            }
            let mut days: Vec<u64> = draft.weekdays.iter().copied().map(u64::from).collect();
            days.sort_unstable();
            days.dedup();
            let daily = days.is_empty() || days.len() == 7;
            Ok(NewSchedule::FixedTime(FixedTime {
                r#type: Default::default(),
                time_of_day: draft.time.clone(),
                weekdays: (!daily).then_some(days),
            }))
        }
        Kind::Once => Ok(NewSchedule::Once(Once {
            r#type: Default::default(),
            run_at: run_at(draft, saved, clock)?,
        })),
        Kind::Interval => Ok(NewSchedule::Interval(Interval {
            r#type: Default::default(),
            every_ms: every_ms(&draft.minutes)?,
        })),
        Kind::Webhook => Ok(NewSchedule::Webhook(Box::new(new_webhook(draft, saved)?))),
    }
}

/// `09:30`, from `00:00` to `23:59`.
fn is_time(text: &str) -> bool {
    let within = |digits: &str, end: u8| {
        digits.len() == 2
            && digits.bytes().all(|digit| digit.is_ascii_digit())
            && digits.parse::<u8>().is_ok_and(|number| number < end)
    };
    text.split_once(':')
        .is_some_and(|(hour, minute)| within(hour, 24) && within(minute, 60))
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
fn every_ms(minutes: &str) -> Result<u64, Problem> {
    let ms = minutes.trim().parse::<f64>().unwrap_or(0.0) * MINUTE as f64;
    let ms = ms.round();
    if (MINUTE as f64..=MAX_SAFE).contains(&ms) {
        Ok(ms as u64)
    } else {
        Err(Problem::new(Field::Minutes, "Give at least one minute."))
    }
}

/// The instant of the day and time in the form, which are those of this computer.
fn run_at(draft: &Draft, saved: Saved<'_>, clock: &dyn Clock) -> Result<String, Problem> {
    if draft.date.is_empty() || !is_time(&draft.time) {
        return Err(Problem::new(Field::Time, "Pick a day and a time."));
    }
    let before = match saved.opened.map(|task| &task.schedule) {
        Some(Schedule::Once(once)) => Some(once.run_at.as_str()),
        _ => None,
    };
    let shown = |at: i64| clock.show(at);
    let before_at = before.and_then(millis);
    if let Some(text) = before
        && before_at
            .and_then(shown)
            .is_some_and(|(date, time)| date == draft.date && time == draft.time)
    {
        return Ok(text.to_owned());
    }
    // In an hour that the clocks repeat, the changed time stays in the half the saved one was in.
    let offset = |at: i64| {
        let (date, time) = shown(at)?;
        Some(millis(&format!("{date}T{time}Z"))? - (at - at.rem_euclid(60_000)))
    };
    let kept = before_at.and_then(offset);
    let found = clock.instants(&draft.date, &draft.time);
    let at = found
        .iter()
        .find(|at| kept.is_some() && offset(**at) == kept)
        .or(found.first());
    let Some(at) = at else {
        let text = "This time does not exist on that day, because the clocks change.";
        return Err(Problem::new(Field::Time, text));
    };
    DateTimeUtc::from_epoch_millis(*at)
        .map(|at| at.to_string())
        .map_err(|_| Problem::new(Field::Time, "Pick a day and a time."))
}

/// Keys and filters that were not edited are left out and the server keeps its own. It can only do
/// so while the task is still the webhook that the form opened with; otherwise all is sent, what
/// is empty included.
fn new_webhook(draft: &Draft, saved: Saved<'_>) -> Result<Webhook, Problem> {
    let whole = saved.live.is_some()
        && (webhook(saved.opened).is_none() || webhook(saved.live).is_none());
    let filters = new_filters(&draft.filters)?;
    let dedupe = Dedupe {
        replay_key: key(&draft.repeat_key, Field::RepeatKey)?,
        coalesce_key: key(&draft.join_key, Field::JoinKey)?,
        coalesce_window_seconds: seconds(&draft.join_seconds)?,
    };
    let (repeat_key, join_key, join_seconds) = keys(saved.opened);
    let keys_changed = draft.repeat_key != repeat_key
        || draft.join_key != join_key
        || draft.join_seconds != join_seconds;
    let filters_changed = !same_filters(&draft.filters, &self::filters(saved.opened));
    Ok(Webhook {
        r#type: Default::default(),
        signature: Some(signature(draft, saved)?),
        dedupe: (whole || keys_changed).then_some(dedupe),
        filters: (whole || filters_changed).then_some(filters),
    })
}

fn same_filters(left: &[Filter], right: &[Filter]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.path == right.path
                && left.rule == right.rule
                && (left.rule == Rule::Exists || left.value == right.value)
        })
}

/// Reads each row with the server's own rules, so what passes here is taken there.
fn new_filters(rows: &[Filter]) -> Result<Vec<NewFilter>, Problem> {
    let at = |index: usize, text: String| Problem {
        field: Field::Filter,
        index,
        text,
    };
    if rows.len() > MAX_FILTERS {
        let text = format!("Use at most {MAX_FILTERS} filters.");
        return Err(at(MAX_FILTERS, text));
    }
    rows.iter()
        .enumerate()
        .map(|(index, row)| new_filter(row).map_err(|text| at(index, text.to_owned())))
        .collect()
}

fn new_filter(row: &Filter) -> Result<NewFilter, &'static str> {
    let path = row.path.trim();
    let exists = json!({ "path": path, "op": "exists" });
    let exists = serde_json::from_value::<NewFilter>(exists)
        .map_err(|_| "Give a path under body, headers or query.")?;
    let value = match row.rule {
        Rule::Exists => return Ok(exists),
        Rule::In => {
            let values = row.value.split(',').map(str::trim);
            let values: Vec<&str> = values.filter(|value| !value.is_empty()).collect();
            json!(values)
        }
        Rule::Equals | Rule::NotEquals | Rule::StartsWith => json!(row.value),
    };
    serde_json::from_value(json!({ "path": path, "op": row.rule.wire(), "value": value }))
        .map_err(|_| "Give at least one value.")
}

fn key(text: &str, field: Field) -> Result<Option<String>, Problem> {
    let key = text.trim();
    if key.is_empty() {
        return Ok(None);
    }
    if serde_json::from_value::<Dedupe>(json!({ "replayKey": key })).is_err() {
        let text = "Name a part of the request, such as {{body.id}}.";
        return Err(Problem::new(field, text));
    }
    Ok(Some(key.to_owned()))
}

fn seconds(text: &str) -> Result<Option<u64>, Problem> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<u64>() {
        Ok(seconds) if (10..=3600).contains(&seconds) => Ok(Some(seconds)),
        _ => Err(Problem::new(
            Field::JoinSeconds,
            "Give whole seconds from 10 to 3600.",
        )),
    }
}

fn signature(draft: &Draft, saved: Saved<'_>) -> Result<Option<Signature>, Problem> {
    if !draft.signed {
        return Ok(None);
    }
    let (header, secret) = (draft.signature_header.trim(), draft.secret.trim());
    if header.is_empty() {
        let text = "Give the header that carries the signature.";
        return Err(Problem::new(Field::Signature, text));
    }
    if secret.is_empty() && !saved.live.is_some_and(has_secret) {
        let text = "Give the secret that signatures are made with.";
        return Err(Problem::new(Field::Signature, text));
    }
    Ok(Some(Signature {
        header: header.to_owned(),
        encoding: draft.signature_encoding.parse().unwrap_or(Encoding::Hex),
        prefix: draft.signature_prefix.clone(),
        secret: (!secret.is_empty()).then(|| secret.to_owned()),
        secret_ref: None,
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::{Value, json};
    use vanish_contracts::ScheduledTask;

    use super::super::testing::{Berlin, World, task};
    use super::{Draft, Field, Filter, Kind, Place, Rule, Saved, blank_draft, draft, input, problem};

    /// What saving sends for a task that nobody else changed meanwhile.
    fn sent(draft: &Draft, task: Option<&ScheduledTask>) -> Value {
        let saved = Saved {
            opened: task,
            live: task,
        };
        let input = input(draft, saved, World::new().known(), &Berlin, "trunk").unwrap();
        serde_json::to_value(input).unwrap()
    }

    fn asked(draft: &Draft) -> (Field, usize, String) {
        let found = problem(draft, Saved::default(), World::new().known(), &Berlin).unwrap();
        (found.field, found.index, found.text)
    }

    /// A new task that could be saved.
    fn filled() -> Draft {
        let model = json!({ "instanceId": "claudeAgent", "model": "claude-sonnet-5" });
        Draft {
            title: " Nightly ".to_owned(),
            prompt: "Check it.".to_owned(),
            model: Some(serde_json::from_value(model).unwrap()),
            ..blank_draft(Some("p1"))
        }
    }

    #[test]
    fn a_new_task_is_sent_whole() {
        let sent = sent(&filled(), None);
        assert_eq!(sent["title"], "Nightly");
        assert_eq!(sent["threadId"], Value::Null);
        assert_eq!(
            sent["schedule"],
            json!({ "type": "fixed_time", "timeOfDay": "09:00", "weekdays": [1, 2, 3, 4, 5] })
        );
        assert_eq!(
            sent["workspaceStrategy"],
            json!({ "type": "worktree", "baseRef": "trunk", "startFromOrigin": true })
        );
        assert!(sent.get("id").is_none());
        assert!(sent.get("requireExisting").is_none());
    }

    #[test]
    fn the_first_problem_is_named_at_its_field() {
        let mut draft = blank_draft(None);
        assert_eq!(asked(&draft).0, Field::Title);
        draft.title = "Nightly".to_owned();
        assert_eq!(asked(&draft).0, Field::Project);
        draft.project = "p1".to_owned();
        assert_eq!(asked(&draft).0, Field::Prompt);
        draft.prompt = "Check it.".to_owned();
        assert_eq!(asked(&draft).0, Field::Model);

        let mut draft = filled();
        draft.place = Place::Checkout;
        assert_eq!(asked(&draft).0, Field::Checkout);
        draft.place = Place::Root;
        draft.kind = Kind::Interval;
        draft.minutes = "0.5".to_owned();
        assert_eq!(asked(&draft).0, Field::Minutes);

        draft.kind = Kind::Webhook;
        let filter = |path: &str, rule, value: &str| Filter {
            path: path.to_owned(),
            rule,
            value: value.to_owned(),
        };
        draft.filters = vec![
            filter("body.action", Rule::Equals, "opened"),
            filter("action", Rule::Exists, ""),
        ];
        let text = "Give a path under body, headers or query.".to_owned();
        assert_eq!(asked(&draft), (Field::Filter, 1, text));
        draft.filters = vec![filter("body.action", Rule::In, " , ")];
        let text = "Give at least one value.".to_owned();
        assert_eq!(asked(&draft), (Field::Filter, 0, text));
        draft.filters.clear();
        draft.join_key = "body.id".to_owned();
        assert_eq!(asked(&draft).0, Field::JoinKey);
        draft.join_key = "{{body.id}}".to_owned();
        draft.join_seconds = "5".to_owned();
        assert_eq!(asked(&draft).0, Field::JoinSeconds);
        draft.join_seconds.clear();
        draft.signed = true;
        assert_eq!(asked(&draft).0, Field::Signature);
    }

    fn hook() -> ScheduledTask {
        let mut hook = task(json!({
            "type": "webhook",
            "signature": { "header": "x-sign", "encoding": "base64", "prefix": "" },
            "dedupe": { "replayKey": "{{headers.id}}" },
            "filters": [{ "path": "body.action", "op": "in", "value": ["opened", "closed"] }],
        }));
        hook.webhook = Some(vanish_contracts::ScheduledTaskWebhookEndpoint {
            path: "/api/hooks/t1/x".to_owned(),
            has_secret: true,
        });
        hook
    }

    #[test]
    fn a_form_leaves_out_what_it_did_not_change() {
        let hook = hook();
        let mut edited = draft(&hook, &Berlin);
        assert_eq!(edited.filters[0].value, "opened, closed");
        edited.title = "Renamed".to_owned();
        let schedule = &sent(&edited, Some(&hook))["schedule"];
        assert_eq!(
            *schedule,
            json!({
                "type": "webhook",
                "signature": { "header": "x-sign", "encoding": "base64", "prefix": "" },
            })
        );
        edited.filters.clear();
        let schedule = &sent(&edited, Some(&hook))["schedule"];
        assert_eq!(schedule["filters"], json!([]));
        assert!(schedule.get("dedupe").is_none());
    }

    #[test]
    fn a_task_that_becomes_a_webhook_sends_empty_settings_too() {
        let task = task(json!({ "type": "interval", "everyMs": 90_000 }));
        let mut edited = draft(&task, &Berlin);
        assert_eq!(edited.minutes, "1.5");
        edited.kind = Kind::Webhook;
        let schedule = &sent(&edited, Some(&task))["schedule"];
        assert_eq!(
            *schedule,
            json!({ "type": "webhook", "signature": null, "dedupe": {}, "filters": [] })
        );
    }

    #[test]
    fn what_the_form_does_not_show_stays() {
        let mut task = task(json!({ "type": "fixed_time", "timeOfDay": "9:05" }));
        task.thread_id = Some(vanish_contracts::ThreadId::new("chat").unwrap());
        task.workspace_strategy = serde_json::from_value(json!({
            "type": "worktree", "baseRef": "develop", "branch": "nightly",
        }))
        .unwrap();
        let mut edited = draft(&task, &Berlin);
        assert_eq!(edited.time, "09:05");
        let kept = sent(&edited, Some(&task));
        assert_eq!(kept["workspaceStrategy"]["branch"], "nightly");
        assert_eq!(kept["threadId"], "chat");
        assert_eq!(kept["requireExisting"], true);
        assert!(kept.get("sendMode").is_none());

        edited.thread = vanish_contracts::ScheduledTaskThreadMode::NewThread;
        edited.steer = true;
        let left = sent(&edited, Some(&task));
        assert_eq!(left["threadId"], Value::Null);
        assert_eq!(left["unbindThread"], true);
        assert_eq!(left["sendMode"], "auto");
    }

    #[test]
    fn a_time_when_the_clocks_change() {
        let mut draft = Draft {
            kind: Kind::Once,
            date: "2026-03-29".to_owned(),
            time: "02:30".to_owned(),
            ..filled()
        };
        assert_eq!(asked(&draft).0, Field::Time);
        draft.date = "2026-10-25".to_owned();
        let run_at = |draft: &Draft, task| sent(draft, task)["schedule"]["runAt"].clone();
        assert_eq!(run_at(&draft, None), "2026-10-25T00:30:00.000Z");

        // The saved time is in the second of the two hours, and so is the changed one.
        let saved = task(json!({ "type": "once", "runAt": "2026-10-25T01:30:20Z" }));
        let mut edited = super::draft(&saved, &Berlin);
        assert_eq!(run_at(&edited, Some(&saved)), "2026-10-25T01:30:20Z");
        edited.time = "02:45".to_owned();
        assert_eq!(run_at(&edited, Some(&saved)), "2026-10-25T01:45:00.000Z");
    }
}
