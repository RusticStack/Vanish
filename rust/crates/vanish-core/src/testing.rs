//! Test support (feature `testing`): reads the recordings of the TypeScript core in
//! `tests/fixtures` (`tests/record/README.md`) into the crate's types, and shows where a
//! result differs from its recording.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use flate2::read::GzDecoder;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use vanish_contracts::{DateTimeUtc, ServerSettings};

use crate::Env;
use crate::decide::{self, Decision, View};
use crate::model::{
    Clock, Command, DispatchOptions, DomainEvent, Effect, EffectCancellation, Error, Facts,
    IdRequest, IdSource, PendingEffect, Plan, PolicyInput, ProjectRecord, ProviderFacts, Records,
    ResolveRuntimePolicy, RuntimePolicy, SessionFacts, SettingsSource, Write,
};
use crate::store::Store;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct LoadError(pub String);

/// Reads one recorded JSON value into a type, naming `what` when it does not fit.
pub fn decode<T: DeserializeOwned>(value: &Value, what: &str) -> Result<T, LoadError> {
    T::deserialize(value).map_err(|error| LoadError(format!("{what}: {error}")))
}

/// A recorded time: epoch milliseconds or ISO text.
pub fn time(value: &Value) -> Result<DateTimeUtc, LoadError> {
    match value.as_i64() {
        Some(millis) => DateTimeUtc::from_epoch_millis(millis)
            .map_err(|error| LoadError(format!("time {millis}: {error}"))),
        None => decode(value, "time"),
    }
}

/// What the texts for models said about features that are gone.
const GONE: [&str; 9] = [
    r#" When pull_request_* tools are listed, use them, ci_logs and ci_rerun for PRs and checks, not forge CLIs, unless the user asks. pull_request_create links for you.
If available, call link_issue for each issue you take on or file, even via CLI; skip issues you only read."#,
    r#"- Another machine: `vanish_environment_links` lists linked ones. Pass its `environmentId` and that machine's `threadId` to Vanish tools. Continuing this thread there: `vanish_thread_handoff`, not a delegate.
- Unlinked ("delegate this to my vps"): `vanish_environment_link` with a `hint` from the user's words, never a pairing code in chat.
"#,
    r#"- A widget for the user's own phone Home Screen: `vanish_widget_set`, never widget code. Code only for a widget their project's app ships.
"#,
    r#"- A user who asks by name to restyle Vanish itself means the app they run: `vanish_theme_read`, then `vanish_theme_set`. One who says they are working on Vanish's source, or on a project's own styles, wants a file edit.
"#,
    r#"- Asked by name to change what Vanish's own sidebar thread rows show: `vanish_theme_set` does that too"#,
    r#"- `vanish_theme_set` also arranges Vanish's own sidebar thread rows. Asked by name to change what they show: use it"#,
    r#", never settings.json, and Vanish's source only when asked to edit it. Any other sidebar is the project's: edit its files.
"#,
    r#"

### Visuals and preview

- Answer data with a trend or comparison with a chart and show any visual asked for here: pass an HTML file or inline HTML to `html_preview`, then `html_render`. A screenshot file or text reply doesn't show it. Never start a server for it. Local images: absolute paths, unresized. Page tools write only on user request. Never use them to show results. An image to post, send or use elsewhere: a `.png` file path, never `html_render`.
- Never use `preview_*` unasked to verify or show your own edit. Use them when the current request asks for browser work, including recording edits, or names a page or tab. Don't repeat preview calls from an earlier turn. Public pages: web fetch or search unless browser work was asked; then preview tools only, no web fetch. Close a tab you opened before you reply, unless the user asked for it or uses it."#,
    "`preview_*`, `device_*`, `html_preview`, `html_render`, ",
];

/// Recorded JSON text with the names the product, its MCP server and its tools have now, and
/// without what [`GONE`] lists.
#[must_use]
pub fn renamed(recorded: &str) -> String {
    const TOOLS: [&str; 16] = [
        "thread",
        "queue",
        "pending",
        "workflow",
        "submit",
        "worktree",
        "preview",
        "environment",
        "theme",
        "widget",
        "mcp_server",
        "project",
        "background",
        "attachment",
        "context",
        "code_",
    ];
    let mut text = recorded
        .replace("T3 Code", "Vanish")
        .replace("t3-direct-tools", "x-vanish-direct-tools")
        .replace("t3-tool-exposure", "x-vanish-tool-exposure")
        .replace("t3-code", "vanish");
    for tool in TOOLS {
        let now = if tool == "code_" { "" } else { tool };
        text = text.replace(&format!("t3_{tool}"), &format!("vanish_{now}"));
    }
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut last = ' ';
    let mut rest = text.as_str();
    while let Some(at) = rest.find("T3") {
        let (before, after) = (&rest[..at], &rest[at + 2..]);
        out.push_str(before);
        last = before.chars().next_back().unwrap_or(last);
        // The `n` of a line break is not part of a word.
        let alone = (!is_word(last) || before.ends_with("\\n")) && !after.starts_with(is_word);
        out.push_str(if alone { "Vanish" } else { "T3" });
        last = '3';
        rest = after;
    }
    out.push_str(rest);
    for gone in GONE {
        let written = Value::from(gone).to_string();
        let written = &written[1..written.len() - 1];
        // Codex got the last section as an entry of its own.
        if let Some(section) = written.strip_prefix("\\n\\n###") {
            let entry = "\"vanish_orchestration_03\":{\"kind\":\"application\",\"value\":\"###";
            out = out.replace(&format!(",{entry}{section}\"}}"), "");
        }
        out = out.replace(written, "");
    }
    out
}

/// One fixture file: its cases, and the rows they refer to by number.
pub struct Fixture {
    pub cases: Vec<Value>,
    rows: HashMap<u64, (String, Value)>,
}

/// What a `decisions` case gives [`crate::decide::decide`].
pub struct DecisionCase {
    pub command: Command,
    pub now: DateTimeUtc,
    /// The state rows, with the projects the recording asked for.
    pub state: Records,
    pub facts: Facts,
    pub ids: RecordedIds,
    /// [`DecideContext::restore_shares_workspace`], which the dispatcher reads from disk.
    pub restore_shares_workspace: bool,
    /// What the caller handed the dispatcher along with the command.
    pub options: DispatchOptions,
}

impl Fixture {
    /// `name` is `decisions`, `writes`, `ingest`, `execute`, `outbox`, `projections`, `streams`
    /// or `recovery`.
    pub fn load(name: &str) -> Result<Self, LoadError> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(format!("{name}.jsonl.gz"));
        let fail = |error: &dyn std::fmt::Display| LoadError(format!("{name}: {error}"));
        let file = std::fs::File::open(&path).map_err(|error| fail(&error))?;
        let mut fixture = Self {
            cases: Vec::new(),
            rows: HashMap::new(),
        };
        for line in BufReader::new(GzDecoder::new(file)).lines() {
            let line = line.map_err(|error| fail(&error))?;
            let mut value: Value =
                serde_json::from_str(&renamed(&line)).map_err(|error| fail(&error))?;
            match value["k"].as_str() {
                Some("row") => {
                    drop_issue_links(&mut value);
                    let id = value["id"]
                        .as_u64()
                        .ok_or_else(|| fail(&"a row without id"))?;
                    let table = value["table"].as_str().unwrap_or_default().to_owned();
                    fixture.rows.insert(id, (table, value["row"].take()));
                }
                Some("schema") => {}
                // The recordings hold thread issue links, which were dropped: their commands
                // are skipped and the links are taken out of everything else.
                _ => {
                    let kind = value["command"]["type"].as_str().unwrap_or_default();
                    if !kind.starts_with("thread.issue.") {
                        drop_issue_links(&mut value);
                        fixture.cases.push(value);
                    }
                }
            }
        }
        Ok(fixture)
    }

    /// The table and content of a row.
    pub fn row(&self, id: &Value) -> Result<(&str, &Value), LoadError> {
        id.as_u64()
            .and_then(|id| self.rows.get(&id))
            .map(|(table, row)| (table.as_str(), row))
            .ok_or_else(|| LoadError(format!("no row {id}")))
    }

    /// The records of a list of row numbers (a case's `state`).
    pub fn state(&self, ids: &Value) -> Result<Records, LoadError> {
        let mut records = Records::default();
        for id in ids.as_array().into_iter().flatten() {
            let (table, row) = self.row(id)?;
            if is_placeholder(row) {
                continue;
            }
            let what = format!("row {id} of {table}");
            macro_rules! push {
                ($field:ident) => {
                    records.$field.push(decode(row, &what)?)
                };
            }
            match table {
                "threads" => push!(threads),
                "runs" => push!(runs),
                "run_attempts" => push!(run_attempts),
                "nodes" => push!(nodes),
                "subagents" => push!(subagents),
                "provider_sessions" => push!(provider_sessions),
                "provider_session_bindings" => push!(session_bindings),
                "provider_threads" => push!(provider_threads),
                "provider_turns" => push!(provider_turns),
                "runtime_requests" => push!(runtime_requests),
                "messages" => push!(messages),
                "plans" => push!(plans),
                "turn_items" => push!(turn_items),
                "turn_item_positions" => push!(turn_item_positions),
                "checkpoint_scopes" => push!(checkpoint_scopes),
                "checkpoints" => push!(checkpoints),
                "context_handoffs" => push!(context_handoffs),
                "context_transfers" => push!(context_transfers),
                "effect_outbox" => records.effects.push(effect_row(row)?),
                "projection_projects" => records.projects.push(project_row(row)?),
                // Today's derived counters and schema notes: the new tables do not have them.
                "metadata" | "turn_item_ordinal_buckets" => {}
                _ => {
                    return Err(LoadError(format!(
                        "{what}: a table the loader does not know"
                    )));
                }
            }
        }
        Ok(records)
    }

    /// The settings a case ran under.
    pub fn settings(&self, case: &Value) -> Result<Arc<ServerSettings>, LoadError> {
        if case["settings"].is_null() {
            // Cases without a row ran with the defaults.
            return decode(&json!({}), "default settings").map(Arc::new);
        }
        let (_, row) = self.row(&case["settings"])?;
        let mut row = row.clone();
        encode_durations(&mut row);
        decode(&row, "settings").map(Arc::new)
    }

    /// Everything a `decisions` case holds.
    pub fn decision(&self, case: &Value) -> Result<DecisionCase, LoadError> {
        let command = decode(&case["command"], "command")?;
        let mut state = self.state(&case["state"])?;
        let mut providers = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        let mut policy = RecordedPolicy::default();
        let mut adapter = None;
        for id in case["asked"].as_array().into_iter().flatten() {
            let (_, asked) = self.row(id)?;
            let (args, result) = (&asked["args"], &asked["result"]);
            match asked["ask"].as_str().unwrap_or_default() {
                "adapters.get" => {
                    let instance = decode(&result["instanceId"], "adapters.get instance")?;
                    let provider = providers.entry(instance).or_insert_with(no_provider);
                    provider.driver = Some(decode(&result["driver"], "adapters.get driver")?);
                    adapter = Some(decode(&result["instanceId"], "adapters.get instance")?);
                }
                "adapters.get.getCapabilities" => {
                    let instance = adapter
                        .clone()
                        .ok_or_else(|| LoadError("capabilities before an adapter".to_owned()))?;
                    providers
                        .entry(instance)
                        .or_insert_with(no_provider)
                        .capabilities = Some(decode(result, "capabilities")?);
                }
                "adapters.list" => {
                    for instance in result.as_array().into_iter().flatten() {
                        providers
                            .entry(decode(instance, "adapters.list")?)
                            .or_insert_with(no_provider);
                    }
                }
                "sessions.get" => {
                    if !result["providerSession"].is_null() {
                        let provider_session: Box<
                            vanish_contracts::OrchestrationV2ProviderSession,
                        > = decode(&result["providerSession"], "sessions.get")?;
                        sessions.insert(
                            provider_session.id.clone(),
                            SessionFacts {
                                provider_session,
                                background_tasks_end_with_process:
                                    result["backgroundTasksEndWithProcess"]
                                        .as_bool()
                                        .unwrap_or(false),
                                idle_timeout: None,
                                running_detached_command: None,
                                has_background_work: false,
                                reports_steer_acceptance: result["reportsSteerAcceptance"]
                                    .as_bool()
                                    .unwrap_or(false),
                            },
                        );
                    }
                }
                "projects.get" => {
                    if !result.is_null() {
                        let project: ProjectRecord = decode(result, "projects.get")?;
                        if !state
                            .projects
                            .iter()
                            .any(|stored| stored.project_id == project.project_id)
                        {
                            state.projects.push(project);
                        }
                    }
                }
                "runtimePolicy.resolve" => {
                    let input = &args[0];
                    policy.answers.push((
                        input["thread"]["id"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                        input["modelSelection"].clone(),
                        decode(result, "runtimePolicy.resolve")?,
                    ));
                }
                other => return Err(LoadError(format!("unknown question {other:?}"))),
            }
        }
        // The fixture leaves out the column that says whose request it is; the store asks its node.
        let owner = &case["command"]["threadId"];
        for request in &state.runtime_requests {
            let open =
                request.status == vanish_contracts::OrchestrationV2RuntimeRequestStatus::Pending;
            if open
                && owner.is_string()
                && state.nodes.iter().all(|node| node.id != request.node_id)
            {
                state.nodes.push(decode(
                    &json!({
                        "id": request.node_id, "threadId": owner, "runId": null,
                        "parentNodeId": null, "rootNodeId": request.node_id,
                        "kind": "approval_request", "status": "waiting", "countsForRun": false,
                        "providerThreadId": null, "providerTurnId": null, "nativeItemRef": null,
                        "runtimeRequestId": request.id, "checkpointScopeId": null,
                        "startedAt": null, "completedAt": null,
                    }),
                    "a request's node",
                )?);
            }
        }
        let facts = Facts {
            settings: self.settings(case)?,
            providers,
            sessions,
            missing_directories: BTreeSet::new(),
            held_for_limit_reset: BTreeSet::new(),
            runtime_policy: Arc::new(policy),
        };
        let cancelled_task = cancelled_task(case)?;
        let mut ids = case["ids"].as_array().cloned().unwrap_or_default();
        // The marker's event is made outside the recorded id allocator.
        if cancelled_task.is_some()
            && let Some(event) = case["out"]["events"]
                .as_array()
                .and_then(|events| events.last())
        {
            ids.push(json!({"kind": "event", "id": event["id"]}));
        }
        // The recorder kept no file system answers; this refusal is the only place one shows.
        let restore_shares_workspace = case["out"]["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("requires an isolated worktree"));
        Ok(DecisionCase {
            restore_shares_workspace,
            options: DispatchOptions {
                cancelled_task,
                ..DispatchOptions::default()
            },
            command,
            now: time(&case["now"])?,
            state,
            facts,
            ids: RecordedIds::new(&Value::Array(ids)),
        })
    }
}

/// The task `cancel_task` marked: the recorder kept the event it became, not the argument.
fn cancelled_task(
    case: &Value,
) -> Result<Option<Box<vanish_contracts::OrchestrationV2Subagent>>, LoadError> {
    let last = case["out"]["events"]
        .as_array()
        .and_then(|events| events.last());
    match last {
        Some(event)
            if case["command"]["type"] == "thread.stop"
                && event["type"] == "subagent.updated"
                && event["threadId"] != case["command"]["threadId"]
                && event["payload"]["cancelledRunId"].is_string() =>
        {
            decode(&event["payload"], "the cancelled task").map(Some)
        }
        _ => Ok(None),
    }
}

fn drop_issue_links(value: &mut Value) {
    match value {
        Value::Object(members) => {
            members.remove("issues");
            members.values_mut().for_each(drop_issue_links);
        }
        Value::Array(items) => items.iter_mut().for_each(drop_issue_links),
        _ => {}
    }
}

/// The recorder kept settings as they were in memory: a span is
/// `{"value":{"_tag":"Millis","millis":n}}` where the wire has `n`.
fn encode_durations(value: &mut Value) {
    if value["value"]["_tag"] == "Millis" {
        *value = value["value"]["millis"].take();
        return;
    }
    match value {
        Value::Object(object) => object.values_mut().for_each(encode_durations),
        Value::Array(array) => array.iter_mut().for_each(encode_durations),
        _ => {}
    }
}

fn no_provider() -> ProviderFacts {
    ProviderFacts {
        driver: None,
        continuation_key: None,
        enabled: true,
        capabilities: None,
        supported_runtime_modes: Vec::new(),
    }
}

/// Some TypeScript tests planted `{}` or `{"obsolete":true}` to see rows deleted. They are not
/// records, and the loader leaves them out.
#[must_use]
pub fn is_placeholder(row: &Value) -> bool {
    row.as_object()
        .is_some_and(|row| row.is_empty() || (row.len() == 1 && row.contains_key("obsolete")))
}

/// An `orchestration_v2_effect_outbox` row as today's columns hold it.
pub fn effect_row(row: &Value) -> Result<Effect, LoadError> {
    let request: Value = serde_json::from_str(row["payload_json"].as_str().unwrap_or_default())
        .map_err(|error| LoadError(format!("effect payload: {error}")))?;
    decode(
        &json!({
            "id": row["effect_id"],
            "commandId": row["command_id"],
            "threadId": row["thread_id"],
            "request": request,
            "status": row["status"],
            "attemptCount": row["attempt_count"],
            "availableAt": row["available_at"],
            "createdAt": row["created_at"],
            "updatedAt": row["updated_at"],
            "completedAt": row["completed_at"],
            "lastError": row["last_error"],
        }),
        "effect_outbox row",
    )
}

/// A row of an `outbox` recording as an [`Effect`] would be written. Those recordings kept no
/// timestamps, so compare with
/// `diff(&outbox_snapshot(row)?, &effect, &["createdAt", "updatedAt", "completedAt"])`.
pub fn outbox_snapshot(row: &Value) -> Result<Value, LoadError> {
    let request: Value = serde_json::from_str(row["payload_json"].as_str().unwrap_or_default())
        .map_err(|error| LoadError(format!("effect payload: {error}")))?;
    Ok(json!({
        "id": row["effect_id"],
        "commandId": row["command_id"],
        "threadId": row["thread_id"],
        "request": request,
        "status": row["status"],
        "attemptCount": row["attempt_count"],
        "availableAt": row["available_at"],
        "lastError": row["last_error"],
    }))
}

/// A `projection_projects` row as today's columns hold it.
pub fn project_row(row: &Value) -> Result<ProjectRecord, LoadError> {
    let parsed = |column: &str| -> Result<Value, LoadError> {
        match row[column].as_str() {
            Some(text) => serde_json::from_str(text)
                .map_err(|error| LoadError(format!("project {column}: {error}"))),
            None => Ok(Value::Null),
        }
    };
    let list = |column: &str| -> Result<Value, LoadError> {
        let value = parsed(column)?;
        Ok(if value.is_null() { json!([]) } else { value })
    };
    decode(
        &json!({
            "projectId": row["project_id"],
            "title": row["title"],
            "hasCustomTitle": row["has_custom_title"].as_i64() == Some(1),
            "workspaceRoot": row["workspace_root"],
            "defaultModelSelection": parsed("default_model_selection_json")?,
            "defaultThreadEnvMode": row["default_thread_env_mode"],
            "autoPull": row["auto_pull"].as_i64() == Some(1),
            "faviconPath": row["favicon_path"],
            "projectIcon": parsed("project_icon_json")?,
            "scripts": list("scripts_json")?,
            "trackedFolders": list("tracked_folders_json")?,
            "pinnedAt": row["pinned_at"],
            "archivedAt": row["archived_at"],
            "createdAt": row["created_at"],
            "updatedAt": row["updated_at"],
            "deletedAt": row["deleted_at"],
        }),
        "projection_projects row",
    )
}

/// Answers `runtimePolicy.resolve` from the recording.
#[derive(Debug, Default)]
struct RecordedPolicy {
    /// (thread id, model selection, answer)
    answers: Vec<(String, Value, RuntimePolicy)>,
}

impl ResolveRuntimePolicy for RecordedPolicy {
    fn resolve(&self, input: PolicyInput<'_>) -> Result<RuntimePolicy, Error> {
        let selection = serde_json::to_value(input.model_selection).unwrap_or_default();
        self.answers
            .iter()
            .find(|(thread, asked, _)| {
                thread == input.thread.id.as_str() && diff(asked, &selection, &[]).is_none()
            })
            .map(|(_, _, policy)| policy.clone())
            .ok_or_else(|| Error::Projection {
                thread_id: input.thread.id.clone(),
                cause: Some("the recording has no runtime policy for this question".to_owned()),
            })
    }
}

/// Hands out a case's ids in order, by kind. An id the recording does not have reads
/// `unrecorded:<kind>:<n>`, so it shows up in the comparison.
#[derive(Debug, Default)]
pub struct RecordedIds {
    queues: Mutex<(BTreeMap<String, VecDeque<String>>, usize)>,
}

impl RecordedIds {
    /// `ids` is a case's list of `{kind, input, id}`.
    #[must_use]
    pub fn new(ids: &Value) -> Self {
        let mut queues: BTreeMap<String, VecDeque<String>> = BTreeMap::new();
        for entry in ids.as_array().into_iter().flatten() {
            if let (Some(kind), Some(id)) = (entry["kind"].as_str(), entry["id"].as_str()) {
                queues
                    .entry(kind.to_owned())
                    .or_default()
                    .push_back(id.to_owned());
            }
        }
        Self {
            queues: Mutex::new((queues, 0)),
        }
    }

    /// How many recorded ids were not asked for.
    #[must_use]
    pub fn left(&self) -> usize {
        let queues = self.queues.lock().unwrap_or_else(PoisonError::into_inner);
        queues.0.values().map(VecDeque::len).sum()
    }
}

impl IdSource for RecordedIds {
    fn allocate(&self, request: IdRequest<'_>) -> String {
        let mut queues = self.queues.lock().unwrap_or_else(PoisonError::into_inner);
        let (queues, missing) = &mut *queues;
        queues
            .get_mut(request.kind())
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| {
                *missing += 1;
                format!("unrecorded:{}:{missing}", request.kind())
            })
    }
}

/// A clock that stands at the recorded time.
#[derive(Debug, Clone, Copy)]
pub struct FixedClock(pub DateTimeUtc);

impl Clock for FixedClock {
    fn now(&self) -> DateTimeUtc {
        self.0
    }
}

/// A clock that a test moves.
#[derive(Debug)]
pub struct StepClock(AtomicI64);

impl StepClock {
    #[must_use]
    pub fn new(now: DateTimeUtc) -> Self {
        Self(AtomicI64::new(now.epoch_millis()))
    }

    pub fn advance(&self, millis: i64) {
        self.0.fetch_add(millis, Ordering::Relaxed);
    }
}

impl Clock for StepClock {
    fn now(&self) -> DateTimeUtc {
        DateTimeUtc::from_epoch_millis(self.0.load(Ordering::Relaxed)).unwrap_or_default()
    }
}

/// The settings of one case.
pub struct FixedSettings(pub Arc<ServerSettings>);

impl SettingsSource for FixedSettings {
    fn settings(&self) -> Arc<ServerSettings> {
        Arc::clone(&self.0)
    }
}

/// Compares a result with its recording, both as the type writes them, so that the decoding
/// defaults of the contract types do not count. `None` when equal, else the differences as
/// [`diff`] shows them.
///
/// `compare(&case["out"]["events"], &plan.events, &[])`
#[must_use]
pub fn compare<T: DeserializeOwned + Serialize>(
    recorded: &Value,
    result: &T,
    ignored: &[&str],
) -> Option<String> {
    let written = |value: &T| {
        serde_json::to_value(value).map_err(|error| format!("cannot be written: {error}"))
    };
    let expected = T::deserialize(recorded)
        .map_err(|error| format!("the recording is not read: {error}"))
        .and_then(|value| written(&value));
    match (expected, written(result)) {
        (Ok(expected), Ok(actual)) => diff(&expected, &actual, ignored),
        (Err(error), _) | (_, Err(error)) => Some(error),
    }
}

/// Where two JSON values differ. `None` when equal; else one line per difference with its
/// place, 20 at most. Object keys in `ignored` are skipped at every depth.
#[must_use]
pub fn diff(expected: &Value, actual: &Value, ignored: &[&str]) -> Option<String> {
    let mut lines = differences(expected, actual, ignored);
    if lines.is_empty() {
        return None;
    }
    let total = lines.len();
    lines.truncate(20);
    if total > lines.len() {
        lines.push(format!("... and {} more", total - lines.len()));
    }
    Some(lines.join("\n"))
}

/// Every line of [`diff`].
#[must_use]
pub fn differences(expected: &Value, actual: &Value, ignored: &[&str]) -> Vec<String> {
    let mut lines = Vec::new();
    walk("$", expected, actual, ignored, &mut lines);
    lines
}

fn walk(path: &str, expected: &Value, actual: &Value, ignored: &[&str], lines: &mut Vec<String>) {
    match (expected, actual) {
        (Value::Object(expected), Value::Object(actual)) => {
            walk_object(path, expected, actual, ignored, lines);
        }
        (Value::Array(expected), Value::Array(actual)) => {
            if expected.len() != actual.len() {
                lines.push(format!(
                    "{path}: expected {} entries, got {}",
                    expected.len(),
                    actual.len()
                ));
            }
            for (index, (expected, actual)) in expected.iter().zip(actual).enumerate() {
                walk(
                    &format!("{path}[{index}]"),
                    expected,
                    actual,
                    ignored,
                    lines,
                );
            }
        }
        // JavaScript has one number type.
        (Value::Number(a), Value::Number(b)) if a.as_f64() == b.as_f64() => {}
        _ if expected == actual => {}
        _ => lines.push(format!(
            "{path}: expected {}, got {}",
            short(expected),
            short(actual)
        )),
    }
}

fn walk_object(
    path: &str,
    expected: &Map<String, Value>,
    actual: &Map<String, Value>,
    ignored: &[&str],
    lines: &mut Vec<String>,
) {
    let kept = |key: &&String| !ignored.contains(&key.as_str());
    for (key, value) in expected.iter().filter(|(key, _)| kept(key)) {
        match actual.get(key) {
            Some(other) => walk(&format!("{path}.{key}"), value, other, ignored, lines),
            None => lines.push(format!("{path}.{key}: missing, expected {}", short(value))),
        }
    }
    for (key, value) in actual.iter().filter(|(key, _)| kept(key)) {
        if !expected.contains_key(key) {
            lines.push(format!(
                "{path}.{key}: not in the recording: {}",
                short(value)
            ));
        }
    }
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(120) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// An empty store in a database file of its own under `dir`.
///
/// # Errors
/// When the database cannot be opened.
pub async fn empty_store(dir: &Path, name: &str) -> Result<Store, Error> {
    let path: PathBuf = dir.join(format!("{name}.sqlite"));
    Store::open(vanish_db::Database::open(path)?).await
}

/// A database in `dir` as the lost process of a `recovery` case left it.
///
/// # Errors
/// When the state cannot be read or stored.
pub async fn lost_process(dir: &Path, case: &Value) -> Result<(Env, Arc<StepClock>), Error> {
    let fail = |error: LoadError| Error::StoredRecord {
        table: "recovery case",
        cause: error.0,
    };
    let store = empty_store(dir, "store").await?;
    let now = time(&case["start"]).map_err(fail)?;
    let events: Vec<DomainEvent> = decode(&case["events"], "events").map_err(fail)?;
    let mut records = Records::default();
    for effect in case["effects"].as_array().into_iter().flatten() {
        let mut effect = effect.clone();
        effect["availableAt"] = effect["createdAt"].clone();
        effect["updatedAt"] = effect["createdAt"].clone();
        effect["completedAt"] = Value::Null;
        effect["lastError"] = Value::Null;
        records
            .effects
            .push(decode(&effect, "effect").map_err(fail)?);
    }
    store
        .transact(move |tx| {
            tx.write(Write {
                events,
                now: Some(now),
                ..Write::default()
            })?;
            tx.load(&records)
        })
        .await?;
    let clock = Arc::new(StepClock::new(now));
    let env = Env {
        store,
        clock: clock.clone(),
        ids: Arc::new(RecordedIds::default()),
        settings: Arc::new(FixedSettings(
            decode(&case["settings"], "settings")
                .map(Arc::new)
                .map_err(fail)?,
        )),
    };
    Ok((env, clock))
}

/// Decides one recorded case: its state goes into `store`, which must be empty, and the
/// decision reads it there. The outer error is the harness's, the inner one the decision's.
///
/// # Errors
/// When the state cannot be loaded.
pub async fn decide_case(store: &Store, case: DecisionCase) -> Result<Result<Plan, Error>, Error> {
    store
        .transact(move |tx| {
            tx.load(&case.state)?;
            let view = View::new(tx.conn());
            let context = match crate::dispatch::decide_context(&view, &case.command, &case.options)
            {
                Ok(context) => crate::model::DecideContext {
                    restore_shares_workspace: case.restore_shares_workspace,
                    ..context
                },
                Err(error) => return Ok(Err(error)),
            };
            let decision = Decision {
                view: &view,
                facts: &case.facts,
                context: &context,
                now: case.now,
                ids: &case.ids,
            };
            Ok(decide::decide(&case.command, &decision))
        })
        .await
}

/// Where a decision differs from its recording: events, effects, cancellations, or the error's
/// tag and message. `None` when it matches.
#[must_use]
pub fn check_decision(case: &Value, result: &Result<Plan, Error>) -> Option<String> {
    let out = &case["out"];
    let recorded_error = out["error"].is_object();
    match result {
        Err(error) if recorded_error => {
            let message = if out["receipt"] == "rejected" {
                error.receipt_message()
            } else {
                error.to_string()
            };
            diff(
                &json!({"tag": out["error"]["tag"], "message": out["error"]["message"]}),
                &json!({"tag": error.tag(), "message": message}),
                &[],
            )
        }
        Err(error) => Some(format!(
            "refused with {}: {}",
            error.tag(),
            error.receipt_message()
        )),
        Ok(_) if recorded_error => Some(format!("expected the error {}", short(&out["error"]))),
        Ok(plan) => {
            let empty = Value::Array(Vec::new());
            let list = |name: &str| {
                if out[name].is_null() {
                    &empty
                } else {
                    &out[name]
                }
            };
            let parts = [
                compare::<Vec<DomainEvent>>(list("events"), &plan.events, &[])
                    .map(|diff| format!("events:\n{diff}")),
                compare::<Vec<PendingEffect>>(list("effects"), &plan.effects, &[])
                    .map(|diff| format!("effects:\n{diff}")),
                compare::<Option<EffectCancellation>>(
                    &out["cancelEffects"],
                    &plan.cancel_effects,
                    &[],
                )
                .map(|diff| format!("cancelEffects:\n{diff}")),
                diff(
                    &out["delegatedCompletionOnlyRunId"],
                    &json!(plan.delegated_completion_only_run_id),
                    &[],
                )
                .map(|diff| format!("delegatedCompletionOnlyRunId: {diff}")),
            ];
            let parts: Vec<String> = parts.into_iter().flatten().collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
    }
}
