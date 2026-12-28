//! `vanish_thread_read` and the rows of `vanish_thread_list`: what a chat is and what was said
//! in it, cut to a size a model gets to see.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::{Map, Value, json};
use vanish_contracts::{
    DateTimeUtc, LastThreadTitleRegeneration, NodeId, OrchestrationV2AppThread as Thread,
    OrchestrationV2AppThreadForkedFrom as ForkedFrom, OrchestrationV2AppThreadSettledOverride,
    OrchestrationV2ConversationMessage as Message, OrchestrationV2CreationSource as Source,
    OrchestrationV2PendingBackgroundTask as BackgroundTask,
    OrchestrationV2ProjectedTurnItem as Row, OrchestrationV2Run as Run,
    OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2ThreadShell as Shell, OrchestrationV2TurnItem as Item,
    OrchestratorMcpThreadBackgroundTask, OrchestratorMcpThreadDetail,
    OrchestratorMcpThreadDetailMovedTo, OrchestratorMcpThreadListItem,
    OrchestratorMcpThreadPullRequest, OrchestratorMcpThreadReadInput,
    OrchestratorMcpThreadReadInputView as ViewKind, OrchestratorMcpThreadReadResult,
    OrchestratorMcpThreadRun, OrchestratorMcpThreadTimelineItem, RunId, RuntimeRequestId, ThreadId,
    ThreadPullRequestLink, ThreadTitleRegeneration, lit,
};
use vanish_core::decide::background::task_holds_completion;
use vanish_core::decide::thread_state::{is_compaction_command, latest_provider_turn_for_attempt};
use vanish_core::decide::{View, citations};
use vanish_core::read::{self, TimelineQuery, without_webhook_token};
use vanish_core::store::reads;

use crate::caller::{Call, is_native_subagent, readable_task_thread};
use crate::error::Failure;
use crate::spawn::group_of;
use crate::text::{page, prefix, slice, utf16_len};

const ITEMS: u64 = 10;
const RUNS: u64 = 1;
const ITEM_CHARS: usize = 500;
/// Claude Code saves results over about 25,000 tokens to a file instead of showing them. Bytes,
/// because a character of Chinese is about one token.
pub(super) const MAX_BYTES: usize = 30_000;
const PULL_REQUESTS: usize = 5;
const TRUNCATED: &str = "Some items are cut off (`textTruncated`). For the rest, raise `maxCharsPerItem`, or read again with that `itemId` and `textOffset=nextTextOffset`.";
const COMMAND: &str = "$ ";
const WITHHELD: &str = "[withheld]";

pub(super) fn json_bytes(value: &impl Serialize) -> usize {
    serde_json::to_string(value).map_or(0, |text| text.len())
}

fn wire<T: std::str::FromStr>(text: &str) -> Result<T, Failure>
where
    T::Err: std::fmt::Display,
{
    text.parse()
        .map_err(|error: T::Err| Failure::internal(&error))
}

/// Awaited work in the background keeps a chat at work after its turn has ended.
pub(super) fn status(shell: &Shell) -> &str {
    if let Some(Some(status)) = &shell.activity_run_status {
        return status.as_str();
    }
    let own = shell.status.as_str();
    if own != "failed"
        && shell
            .pending_background_tasks
            .iter()
            .any(task_holds_completion)
    {
        return "waiting";
    }
    own
}

pub(super) fn is_snoozed(shell: &Shell, now: DateTimeUtc) -> bool {
    shell
        .snoozed_until
        .flatten()
        .is_some_and(|until| until > now)
}

struct State {
    settled: bool,
    settled_at: Option<String>,
    snoozed: bool,
    snoozed_until: Option<String>,
}

fn state(shell: &Shell, now: DateTimeUtc) -> State {
    let settled = shell.settled_override == Some(OrchestrationV2AppThreadSettledOverride::Settled);
    let snoozed = is_snoozed(shell, now);
    State {
        settled,
        settled_at: shell
            .settled_at
            .filter(|_| settled)
            .map(|at| at.to_string()),
        snoozed,
        snoozed_until: shell
            .snoozed_until
            .flatten()
            .filter(|_| snoozed)
            .map(|until| until.to_string()),
    }
}

struct PullRequests {
    shown: Vec<OrchestratorMcpThreadPullRequest>,
    all: u64,
    open: u64,
}

fn pull_requests(links: Option<&Vec<ThreadPullRequestLink>>) -> PullRequests {
    let visible: Vec<&ThreadPullRequestLink> = links
        .into_iter()
        .flatten()
        .filter(|link| link.source.as_str() != "stack-dismissed")
        .collect();
    let state = |link: &ThreadPullRequestLink| link.snapshot.as_ref().map(|known| known.state);
    let mut open: Vec<&ThreadPullRequestLink> = visible
        .iter()
        .copied()
        .filter(|link| {
            state(link).is_none_or(|state| !matches!(state.as_str(), "merged" | "closed"))
        })
        .collect();
    let updated = |link: &ThreadPullRequestLink| {
        let at = link
            .snapshot
            .as_ref()
            .and_then(|known| known.updated_at.as_ref())
            .unwrap_or(&link.linked_at);
        at.parse::<DateTimeUtc>().ok()
    };
    open.sort_by_key(|link| std::cmp::Reverse((link.watch.is_some(), updated(link))));
    PullRequests {
        all: visible.len() as u64,
        open: open.len() as u64,
        shown: open
            .into_iter()
            .take(PULL_REQUESTS)
            .map(|link| OrchestratorMcpThreadPullRequest {
                host: vanish_github::repo::host_key(link.host.trim()),
                repository: link.repository.clone(),
                number: link.number,
                url: link.url.clone(),
                source: link.source,
                state: state(link),
                watching: link.watch.is_some(),
                watch_started_at: link.watch.as_ref().map(|watch| watch.started_at.clone()),
            })
            .collect(),
    }
}

fn background_tasks(shell: &Shell) -> Result<Vec<OrchestratorMcpThreadBackgroundTask>, Failure> {
    shell
        .pending_background_tasks
        .iter()
        .map(|task| {
            // Whole shell commands stand here; one of them could fill the answer.
            let mut value = json!(task);
            let child = match task {
                BackgroundTask::Subagent(_) => value["childThreadId"].take(),
                _ => Value::Null,
            };
            let mut shown = Map::new();
            for name in ["taskId", "runId", "kind", "description", "awaited"] {
                if let Some(field) = value.get_mut(name).filter(|field| !field.is_null()) {
                    shown.insert(name.to_owned(), field.take());
                }
            }
            if let Some(Value::String(text)) = shown.get_mut("description")
                && utf16_len(text) > ITEM_CHARS
            {
                *text = format!("{}...", prefix(text, ITEM_CHARS - 3).trim_end());
            }
            if !child.is_null() {
                shown.insert("childThreadId".to_owned(), child);
            }
            serde_json::from_value(Value::Object(shown)).map_err(|error| Failure::internal(&error))
        })
        .collect()
}

fn moved_to(shell: &Shell) -> Option<OrchestratorMcpThreadDetailMovedTo> {
    let handoff = json!(shell.handoff.as_ref()?);
    if handoff["state"] != "departed" {
        return None;
    }
    serde_json::from_value(json!({
        "environmentId": handoff["environmentId"],
        "label": handoff["label"],
        "threadId": handoff["threadId"],
    }))
    .ok()
}

/// The text of an item, whole.
fn item_text(item: &Item) -> Option<String> {
    let value = json!(item);
    let text = |name: &str| value[name].as_str().map(str::to_owned);
    let lines = |parts: Vec<Option<String>>| {
        Some(parts.into_iter().flatten().collect::<Vec<_>>().join("\n"))
    };
    let picked = |names: &[&str]| {
        let mut picked = Map::new();
        for name in names {
            if let Some(field) = value.get(*name) {
                picked.insert((*name).to_owned(), field.clone());
            }
        }
        Some(Value::Object(picked).to_string())
    };
    match item {
        Item::Notification(_) => lines(vec![text("summary"), text("detail")]),
        Item::UserMessage(message) => {
            Some(citations::expand_for_provider(&message.text).into_owned())
        }
        Item::AssistantMessage(_) | Item::Reasoning(_) => text("text"),
        Item::ProposedPlan(_) => text("markdown"),
        Item::TodoList(list) => lines(
            std::iter::once(list.explanation.clone())
                .chain(
                    list.steps
                        .iter()
                        .map(|step| Some(format!("[{}] {}", step.status, step.text))),
                )
                .collect(),
        ),
        Item::UserInputRequest(_) => {
            let answer = &value["questionAnswer"];
            if answer.is_null() {
                return Some(value["questions"].to_string());
            }
            let mut shown = json!({ "answers": answer["answers"] });
            let files: Map<String, Value> = answer["attachmentsByQuestionId"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(question, files)| {
                    let files: Vec<Value> = files
                        .as_array()?
                        .iter()
                        .map(|file| {
                            json!({
                                "type": file["type"],
                                "id": file["id"],
                                "name": file["name"],
                                "mimeType": file["mimeType"],
                                "sizeBytes": file["sizeBytes"],
                            })
                        })
                        .collect();
                    (!files.is_empty()).then(|| (question.clone(), Value::Array(files)))
                })
                .collect();
            if !files.is_empty() {
                shown["attachmentsByQuestionId"] = Value::Object(files);
            }
            shown["questions"] = value["questions"].clone();
            Some(shown.to_string())
        }
        Item::FileChange(_) => {
            let count = |name: &str| value[name].as_u64();
            let (added, removed) = (count("additions"), count("deletions"));
            let counts = (added.is_some() || removed.is_some()).then(|| {
                format!(
                    "+{} -{}",
                    added.unwrap_or_default(),
                    removed.unwrap_or_default()
                )
            });
            let change = text("diffStr").or_else(|| text("newStr"));
            lines(vec![text("fileName"), counts, change])
        }
        Item::CommandExecution(_) => lines(vec![
            text("input").map(|input| format!("{COMMAND}{input}")),
            text("output"),
        ]),
        Item::FileSearch(_) => picked(&["pattern", "results"]),
        Item::WebSearch(_) => picked(&["patterns", "results"]),
        Item::ApprovalRequest(_) => lines(vec![
            text("prompt").or_else(|| text("requestKind")),
            text("reason"),
        ]),
        Item::Checkpoint(_) => Some(value["files"].to_string()),
        Item::RunInterruptRequest(_) | Item::RunInterruptResult(_) | Item::SystemNotice(_) => {
            text("message")
        }
        Item::Error(_) => value["failure"]["message"].as_str().map(str::to_owned),
        Item::Compaction(_) => text("summary"),
        Item::Handoff(_) => text("summary").or_else(|| {
            Some(format!(
                "{} handoff to {}",
                text("strategy")?,
                text("toProviderInstanceId")?
            ))
        }),
        Item::Fork(_) => Some(format!("Forked to thread {}.", text("targetThreadId")?)),
        Item::ThreadCreated(_) => Some(format!(
            "Created thread {} with {} ({}).",
            text("targetThreadId")?,
            text("targetProviderInstanceId")?,
            text("targetModel")?
        )),
        Item::SecretRequest(_) => Some(format!(
            "Asked the user for {}: {}.",
            text("label")?,
            text("secretStatus")?
        )),
        Item::HandoffRequest(_) => Some(format!(
            "Asked the user to move this thread{}: {}",
            text("label").map_or_else(String::new, |label| format!(" to {label}")),
            match text("failure") {
                None => format!("{}.", text("handoffStatus")?),
                Some(failure) => {
                    format!("{}, but the move failed: {failure}", text("handoffStatus")?)
                }
            }
        )),
        Item::LinkRequest(_) => {
            let place = text("url").unwrap_or_else(|| "an environment".to_owned());
            let status = text("linkStatus")?;
            Some(if status == "linked" {
                format!(
                    "Linked {} ({}).",
                    text("linkedLabel").unwrap_or(place),
                    text("linkedAccess").unwrap_or_default()
                )
            } else {
                format!("Asked the user to link {place}: {status}.")
            })
        }
        Item::Subagent(_) => text("result")
            .or_else(|| text("progress"))
            .or_else(|| text("prompt")),
        Item::DynamicTool(_) => {
            let mut shown = Map::new();
            for name in ["toolName", "input", "output", "outputExpired"] {
                if let Some(field) = value.get(name) {
                    shown.insert(name.to_owned(), field.clone());
                }
            }
            // The secret a webhook is signed with.
            if let Some(secret) = shown
                .get_mut("input")
                .and_then(|input| input.pointer_mut("/schedule/signature/secret"))
                .filter(|secret| secret.is_string())
            {
                *secret = WITHHELD.into();
            }
            Some(Value::Object(shown).to_string())
        }
    }
}

fn file_operation(value: &Value) -> Value {
    let changes = value["changes"].as_array().filter(|all| !all.is_empty());
    let Some(changes) = changes else {
        return value["operation"].clone();
    };
    let [change] = changes.as_slice() else {
        return Value::Null;
    };
    match change["operation"].as_str().unwrap_or_default() {
        "add" | "added" | "create" => json!("create"),
        "modify" | "modified" | "update" | "edit" => {
            let from = change["oldPath"].as_str().filter(|path| !path.is_empty());
            let moved = from.is_some_and(|path| change["path"].as_str() != Some(path));
            json!(if moved { "move" } else { "edit" })
        }
        "delete" | "deleted" => json!("delete"),
        "move" => json!("move"),
        _ => Value::Null,
    }
}

/// An item with everything a page of it is made of.
struct Entry {
    row: Row,
    value: Value,
    text: Option<String>,
    message: Option<Message>,
    offset: usize,
}

fn system_wrote(message: &Message) -> bool {
    is_compaction_command(&message.text, !message.attachments.is_empty())
        && (message.idle_compaction.is_some()
            || (message.created_by.as_str() == "agent"
                && message.creation_source == Source::Server))
}

impl Entry {
    fn show(
        &self,
        max_chars: usize,
        title: Option<&str>,
    ) -> Result<OrchestratorMcpThreadTimelineItem, Failure> {
        let value = &self.value;
        let whole = self.text.as_deref().unwrap_or_default();
        let (start, end, more) = page(whole, self.offset, max_chars);
        let more = more && self.text.is_some();
        let mut shown = OrchestratorMcpThreadTimelineItem {
            position: self.row.position,
            visibility: self.row.visibility,
            source_thread_id: self.row.source_thread_id.clone(),
            item_id: self.row.source_item_id.clone(),
            subagent_id: match &self.row.item {
                Item::Subagent(item) => Some(item.subagent_id.clone()),
                _ => None,
            },
            run_id: serde_json::from_value(value["runId"].clone()).unwrap_or_default(),
            message_id: match &self.row.item {
                Item::UserMessage(item) => Some(item.message_id.clone()),
                Item::AssistantMessage(item) => Some(item.message_id.clone()),
                _ => None,
            },
            created_by: match &self.message {
                Some(message) if system_wrote(message) => Some(wire("system")?),
                message => message.as_ref().map(|message| message.created_by),
            },
            creation_source: self.message.as_ref().map(|message| message.creation_source),
            sender_thread_id: self
                .message
                .as_ref()
                .and_then(|message| message.sender_thread_id.clone()),
            r#type: value["type"].as_str().unwrap_or_default().to_owned(),
            file_operation: match &self.row.item {
                Item::FileChange(_) => serde_json::from_value(file_operation(value)).ok(),
                _ => None,
            },
            status: wire(value["status"].as_str().unwrap_or_default())?,
            title: title.map(str::to_owned),
            command_description: None,
            command_description_truncated: None,
            text: self
                .text
                .is_some()
                .then(|| slice(whole, start, end).to_owned()),
            command_input: None,
            command_output: None,
            text_truncated: more,
            next_text_offset: more.then_some(Some(end as u64)),
            updated_at: value["updatedAt"].as_str().unwrap_or_default().to_owned(),
        };
        if let Item::CommandExecution(command) = &self.row.item {
            let input_end = COMMAND.len() + utf16_len(&without_webhook_token(&command.input));
            shown.command_input =
                Some(slice(whole, start.max(COMMAND.len()), end.min(input_end)).to_owned());
            if command.output.is_some() && end > input_end {
                shown.command_output = Some(slice(whole, start.max(input_end + 1), end).to_owned());
            }
            if let Some(description) = value["description"].as_str().filter(|_| start == 0) {
                let description = without_webhook_token(description);
                let (_, end, more) = page(&description, 0, max_chars);
                shown.command_description = Some(slice(&description, 0, end).to_owned());
                shown.command_description_truncated = more.then_some(lit::True);
            }
        }
        Ok(shown)
    }

    fn title(&self) -> Option<&str> {
        self.value["title"].as_str()
    }

    /// The item with its text cut, and a very long title too, until it fits.
    fn within(
        &self,
        max_chars: usize,
        budget: usize,
    ) -> Result<OrchestratorMcpThreadTimelineItem, Failure> {
        let longest = |title: Option<&str>| {
            let chars = longest_fitting(2, max_chars.saturating_sub(1), |chars| {
                Ok(json_bytes(&self.show(chars, title)?) <= budget)
            })?;
            self.show(chars.max(1), title)
        };
        let shown = longest(self.title())?;
        let Some(title) = self.title().filter(|_| json_bytes(&shown) > budget) else {
            return Ok(shown);
        };
        let cut = |chars: usize| {
            let (_, end, _) = page(title, 0, chars);
            slice(title, 0, if chars == 0 { 0 } else { end })
        };
        // Half the room for the title keeps the pages of the text useful.
        let chars = longest_fitting(1, utf16_len(title).saturating_sub(1), |chars| {
            let mut shown = shown.clone();
            shown.title = Some(cut(chars).to_owned());
            Ok(json_bytes(&shown) <= budget / 2)
        })?;
        longest(Some(cut(chars)))
    }
}

/// The longest length from `low` to `high` that fits, or the one below `low`.
fn longest_fitting(
    mut low: usize,
    mut high: usize,
    fits: impl Fn(usize) -> Result<bool, Failure>,
) -> Result<usize, Failure> {
    let mut best = low - 1;
    while low <= high {
        let middle = usize::midpoint(low, high);
        if fits(middle)? {
            best = middle;
            low = middle + 1;
        } else {
            high = middle - 1;
        }
    }
    Ok(best)
}

/// All a read takes from the database at once.
struct Records {
    thread: Thread,
    runs: Vec<Run>,
    executed: Vec<Option<String>>,
    run_count: u64,
    waiting_run: Option<RunId>,
    pending_requests: u64,
    questions: Vec<RuntimeRequestId>,
    rows: Vec<Entry>,
    total: u64,
    has_more: bool,
    has_earlier: bool,
}

struct Wanted {
    runs: Option<u64>,
    query: TimelineQuery,
    offset: usize,
    first_page: bool,
}

fn records(
    conn: &vanish_db::rusqlite::Connection,
    id: &ThreadId,
    wanted: &Wanted,
) -> Result<Option<Records>, vanish_core::model::Error> {
    let view = View::new(conn);
    let Some(thread) = reads::thread(conn, id)? else {
        return Ok(None);
    };
    let timeline = read::timeline_page(conn, id, &wanted.query)?;
    let before = wanted.query.before_position.unwrap_or(u64::MAX);
    let first_page = wanted.first_page && before >= timeline.total_items;
    let limit = wanted.runs.unwrap_or(if first_page { RUNS } else { 0 });
    let runs: Vec<Run> = view.bodies(
        "runs",
        "SELECT body FROM runs WHERE thread_id = ?1 ORDER BY ordinal DESC LIMIT ?2",
        (id.as_str(), i64::try_from(limit).unwrap_or(i64::MAX)),
    )?;
    let turns = if runs.is_empty() {
        Vec::new()
    } else {
        view.provider_turns(id)?.to_vec()
    };
    let run_count: i64 = conn.query_row(
        "SELECT count(*) FROM runs WHERE thread_id = ?1",
        [id.as_str()],
        |row| row.get(0),
    )?;
    let requests = reads::pending_runtime_requests(conn, id)?;
    let mut rows = Vec::with_capacity(timeline.items.len());
    for row in timeline.items {
        let message = match &row.item {
            Item::UserMessage(item) => Some(&item.message_id),
            Item::AssistantMessage(item) => Some(&item.message_id),
            _ => None,
        };
        let message = match message {
            Some(message) => view.message(message)?,
            None => None,
        };
        rows.push(Entry {
            text: item_text(&row.item).map(|text| match without_webhook_token(&text) {
                std::borrow::Cow::Borrowed(_) => text,
                std::borrow::Cow::Owned(cleaned) => cleaned,
            }),
            value: json!(row.item),
            message,
            row,
            offset: wanted.offset,
        });
    }
    Ok(Some(Records {
        thread,
        executed: runs
            .iter()
            .map(|run| {
                latest_provider_turn_for_attempt(&turns, run.active_attempt_id.as_ref())
                    .and_then(|turn| turn.model.clone())
            })
            .collect(),
        runs,
        run_count: run_count.unsigned_abs(),
        waiting_run: view
            .live_runs(id)?
            .into_iter()
            .filter(|run| run.status == RunStatus::Waiting)
            .max_by_key(|run| run.ordinal)
            .map(|run| run.id),
        pending_requests: requests.len() as u64,
        questions: requests
            .iter()
            .filter(|request| {
                request.kind.as_str() == "user_input"
                    && matches!(request.response_capability, Capability::Live(_))
                    // A question of a turn that ended needs no answer any more.
                    && turns.iter().any(|turn| {
                        request.provider_turn_id.as_ref() == Some(&turn.id)
                            && turn.status.as_str() == "running"
                    })
            })
            .map(|request| request.id.clone())
            .collect(),
        rows,
        total: timeline.total_items,
        has_more: timeline.has_more,
        has_earlier: timeline.has_earlier,
    }))
}

impl Call<'_> {
    fn groups_shown(&self) -> bool {
        self.env().settings.settings().thread_groups_enabled
    }

    pub(super) fn list_item(
        &self,
        shell: &Shell,
        now: DateTimeUtc,
    ) -> Result<OrchestratorMcpThreadListItem, Failure> {
        let state = state(shell, now);
        let pull_requests = pull_requests(shell.pull_requests.as_ref());
        Ok(OrchestratorMcpThreadListItem {
            thread_id: shell.id.clone(),
            project_id: shell.project_id.clone(),
            title: shell.title.clone(),
            link: Some(self.link(&shell.id, &shell.title)),
            created_by: shell.created_by,
            creation_source: shell.creation_source,
            status: wire(status(shell))?,
            latest_run_id: shell.latest_run_id.clone(),
            provider_instance_id: shell.model_selection.instance_id.clone(),
            model: shell.model_selection.model.clone(),
            runtime_mode: shell.runtime_mode,
            interaction_mode: shell.interaction_mode,
            linked_pull_request: shell.linked_pull_request.clone().flatten(),
            pull_requests: Some(pull_requests.shown),
            pull_request_count: Some(pull_requests.all),
            open_pull_request_count: Some(pull_requests.open),
            settled: state.settled,
            settled_at: state.settled_at,
            snoozed: state.snoozed,
            snoozed_until: state.snoozed_until,
            pinned: Some(shell.pinned_at.flatten().is_some()),
            group: group_of(shell).filter(|_| self.groups_shown()).cloned(),
            blocked_on_thread_wait: Some(shell.blocked_on_thread_wait == Some(true)),
            pending_background_tasks: Some(background_tasks(shell)?),
            waiting_for_input: Some(shell.pending_runtime_request.is_some()),
            parent_thread_id: shell.lineage.parent_thread_id.clone(),
            relationship_to_parent: shell.lineage.relationship_to_parent,
            read_only: is_native_subagent(shell).then_some(lit::True),
            moved_to: moved_to(shell),
            delegated_from: shell.delegated_from.clone(),
            archived_at: shell.archived_at.map(|at| at.to_string()),
            item_count: shell.visible_item_count,
            created_at: shell.created_at.to_string(),
            updated_at: shell.updated_at.to_string(),
        })
    }

    fn detail(
        &self,
        shell: &Shell,
        records: &Records,
        first_page: bool,
    ) -> Result<OrchestratorMcpThreadDetail, Failure> {
        let thread = &records.thread;
        let state = state(shell, self.env().clock.now());
        let pull_requests = pull_requests(thread.pull_requests.as_ref());
        let shows_pull_requests = first_page && pull_requests.open > 0;
        let tasks = background_tasks(shell)?;
        let waits = shell
            .activity_run_status
            .as_ref()
            .and_then(Option::as_ref)
            .is_some_and(|status| status.as_str() == "waiting");
        let active_run_id = match &shell.active_run_id {
            Some(run) => Some(run.clone()),
            None if !waits => None,
            None if shell.status.as_str() == "waiting" => shell.latest_run_id.clone(),
            None => records.waiting_run.clone(),
        };
        Ok(OrchestratorMcpThreadDetail {
            thread_id: thread.id.clone(),
            project_id: thread.project_id.clone(),
            title: thread.title.clone(),
            link: Some(self.link(&thread.id, &thread.title)),
            created_by: thread.created_by,
            creation_source: thread.creation_source,
            status: wire(status(shell))?,
            latest_run_id: shell.latest_run_id.clone(),
            active_run_id,
            provider_instance_id: thread.model_selection.instance_id.clone(),
            model: thread.model_selection.model.clone(),
            runtime_mode: thread.runtime_mode,
            interaction_mode: thread.interaction_mode,
            linked_pull_request: thread.linked_pull_request.clone().flatten(),
            pull_requests: shows_pull_requests.then_some(pull_requests.shown),
            pull_request_count: (pull_requests.all > 0).then_some(pull_requests.all),
            open_pull_request_count: shows_pull_requests.then_some(pull_requests.open),
            title_regeneration: thread.title_regeneration.clone().flatten().map(|running| {
                ThreadTitleRegeneration {
                    request_id: running.request_id,
                    started_at: running.started_at.to_string(),
                }
            }),
            last_title_regeneration: thread
                .last_title_regeneration
                .clone()
                .flatten()
                .map(|last| {
                    Some(LastThreadTitleRegeneration {
                        status: last.status,
                        message: last.message,
                        request_id: last.request_id,
                        completed_at: last.completed_at.to_string(),
                    })
                }),
            branch: thread.branch.clone(),
            worktree_path: thread.worktree_path.clone(),
            parent_thread_id: thread.lineage.parent_thread_id.clone(),
            relationship_to_parent: thread.lineage.relationship_to_parent,
            read_only: is_native_subagent(shell).then_some(lit::True),
            moved_to: moved_to(shell),
            delegated_from: thread.delegated_from.clone(),
            run_count: records.run_count,
            item_count: records.total,
            pending_request_count: records.pending_requests,
            pending_question_request_ids: (!records.questions.is_empty())
                .then(|| records.questions.clone()),
            archived: thread.archived_at.is_some(),
            settled: state.settled,
            settled_at: state.settled_at,
            snoozed: state.snoozed,
            snoozed_until: state.snoozed_until,
            pinned: shell.pinned_at.flatten().is_some().then_some(true),
            group: group_of(shell).filter(|_| self.groups_shown()).cloned(),
            blocked_on_thread_wait: (shell.blocked_on_thread_wait == Some(true)).then_some(true),
            pending_background_tasks: (!tasks.is_empty()).then_some(tasks),
            created_at: thread.created_at.to_string(),
            updated_at: thread.updated_at.to_string(),
        })
    }

    pub async fn read_thread(
        &self,
        input: OrchestratorMcpThreadReadInput,
    ) -> Result<OrchestratorMcpThreadReadResult, Failure> {
        self.reads().await?;
        let mut shell = self.shell(&input.thread_id).await?;
        if shell.is_none()
            && let Some(id) = readable_task_thread(&input.thread_id)
        {
            shell = self.shell(&id).await?;
        }
        let Some(shell) = shell else {
            let gone = format!("Thread {} is no longer available.", input.thread_id);
            return Err(self.not_found(&input.thread_id, &gone).await);
        };
        let newest_first = input.before_position.is_some() || input.after_position.is_none();
        // The largest place SQLite counts to.
        let end = i64::MAX.unsigned_abs();
        let wanted = Wanted {
            runs: input.run_limit,
            query: TimelineQuery {
                limit: usize::try_from(input.limit.unwrap_or(ITEMS)).unwrap_or(usize::MAX),
                after_position: input.after_position.and_then(|at| u64::try_from(at).ok()),
                before_position: newest_first
                    .then(|| input.before_position.unwrap_or(end).min(end)),
                activity: input.view == Some(ViewKind::Activity),
                item_id: input.item_id.clone(),
            },
            offset: input
                .item_id
                .as_ref()
                .and(input.text_offset)
                .map_or(0, |offset| usize::try_from(offset).unwrap_or(usize::MAX)),
            first_page: input.after_position.is_none() && input.item_id.is_none(),
        };
        let (id, first_page, before) = (
            shell.id.clone(),
            wanted.first_page,
            wanted.query.before_position.unwrap_or(end),
        );
        let records = self.read(move |conn| records(conn, &id, &wanted)).await?;
        let Some(records) = records else {
            return Err(Failure::unavailable());
        };
        let first_page = first_page && before >= records.total;
        let thread = self.detail(&shell, &records, first_page)?;
        let recent_runs = records
            .runs
            .iter()
            .zip(&records.executed)
            .map(|(run, executed)| OrchestratorMcpThreadRun {
                run_id: run.id.clone(),
                ordinal: run.ordinal,
                status: run.status,
                provider_instance_id: run.model_selection.instance_id.clone(),
                model: run.model_selection.model.clone(),
                executed_model: executed.clone().map(Some),
                requested_at: run.requested_at.to_string(),
                started_at: run.started_at.map(|at| at.to_string()),
                completed_at: run.completed_at.map(|at| at.to_string()),
            })
            .collect();
        let mut result = OrchestratorMcpThreadReadResult {
            thread,
            recent_runs,
            items: Vec::new(),
            next_position: None,
            has_more: false,
            earlier_position: records.has_earlier.then_some(Some(0)),
            note: Some(TRUNCATED.to_owned()),
        };
        let max_chars = input.max_chars_per_item.map_or(ITEM_CHARS, |chars| {
            usize::try_from(chars).unwrap_or(usize::MAX)
        });
        // A very long title of the chat must not leave the items without room.
        let budget = MAX_BYTES
            .saturating_sub(json_bytes(&result))
            .max(MAX_BYTES / 2);
        let mut items = Vec::new();
        let mut bytes = 0;
        let mut rows: Vec<&Entry> = records.rows.iter().collect();
        if newest_first {
            rows.reverse();
        }
        for entry in rows {
            let shown = entry.show(max_chars, entry.title())?;
            bytes += json_bytes(&shown) + usize::from(!items.is_empty());
            if bytes <= budget {
                items.push(shown);
                continue;
            }
            if items.is_empty() {
                items.push(entry.within(max_chars, budget)?);
            }
            break;
        }
        let cut = items.len() < records.rows.len();
        if newest_first {
            items.reverse();
        }
        // A read past the end of a text shows nothing that could count as read.
        let past_end = input.text_offset.unwrap_or_default() > 0
            && items
                .iter()
                .all(|item| item.text.as_deref().unwrap_or_default().is_empty());
        if !past_end {
            self.acknowledge_shown(&records.thread, &items).await?;
        }
        result.next_position = items.last().map(|item| item.position);
        result.has_more = records.has_more || (!newest_first && cut);
        result.earlier_position = items
            .first()
            .filter(|_| records.has_earlier || (newest_first && cut))
            .map(|item| Some(item.position));
        result.note = items
            .iter()
            .any(|item| item.text_truncated)
            .then(|| TRUNCATED.to_owned());
        result.items = items;
        Ok(result)
    }

    /// A page that shows the whole result of one of the caller's own tasks counts as its
    /// delivery.
    async fn acknowledge_shown(
        &self,
        thread: &Thread,
        items: &[OrchestratorMcpThreadTimelineItem],
    ) -> Result<(), Failure> {
        let Some(own) = self.own_id() else {
            return Ok(());
        };
        if thread.lineage.parent_thread_id.as_ref() != Some(own)
            || !vanish_core::decide::thread_state::is_subagent_lineage(&thread.lineage)
        {
            return Ok(());
        }
        let first = match &thread.forked_from {
            Some(ForkedFrom::Node(node)) => Some(node.node_id.clone()),
            _ => None,
        };
        let runs: BTreeSet<RunId> = items
            .iter()
            .filter(|item| item.source_thread_id == thread.id)
            .filter_map(|item| item.run_id.clone())
            .collect();
        let id = thread.id.clone();
        let tasks: BTreeSet<NodeId> = self
            .read(move |conn| {
                let view = View::new(conn);
                let mut tasks = BTreeSet::new();
                for run in runs {
                    if let Some(run) = view.run(&id, &run)? {
                        tasks.extend(run.delegated_task_id.or_else(|| first.clone()));
                    }
                }
                Ok(tasks)
            })
            .await?;
        for task in tasks {
            let Some(report) = self.mcp.threads.task_report(own, &task).await? else {
                continue;
            };
            let shows = |matches: &dyn Fn(&OrchestratorMcpThreadTimelineItem) -> bool| {
                items.iter().any(|item| {
                    item.source_thread_id == thread.id
                        && !item.text_truncated
                        && item.text.is_some()
                        && matches(item)
                })
            };
            let whole = shows(&|item| {
                report.turn_item_id.as_ref() == Some(&item.item_id)
                    || (report.message_id.is_some() && item.message_id == report.message_id)
            }) && report
                .notice
                .as_ref()
                .is_none_or(|notice| shows(&|item| item.text.as_ref() == Some(notice)));
            if whole
                && let Some(read) = self.mcp.threads.read_task(own, &task).await?
                && read.is_unacknowledged()
            {
                self.acknowledge(&task, "thread-read-acknowledge").await?;
            }
        }
        Ok(())
    }
}
