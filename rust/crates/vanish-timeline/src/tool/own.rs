//! Vanish MCP tool names, row labels and group summaries.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use serde_json::{Map, Value};
use vanish_contracts::pull::{PullPage, valid_number};

use super::own_table::{MCP_SERVER_REMOVE, SERVER_ALIASES, TOOLS};
use crate::row::{Icon, ToolStatus};
use crate::text::trimmed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Definition {
    action: &'static str,
    running: &'static str,
    completed: &'static str,
    object: &'static str,
    pub summary: &'static str,
    pub icon: Icon,
    /// The label may name the pull request instead of the object.
    takes_number: bool,
}

pub(super) const fn def(
    action: &'static str,
    running: &'static str,
    completed: &'static str,
    object: &'static str,
    summary: &'static str,
    icon: Icon,
    takes_number: bool,
) -> Definition {
    Definition {
        action,
        running,
        completed,
        object,
        summary,
        icon,
        takes_number,
    }
}

fn known(name: &str) -> Option<(&'static str, &'static Definition)> {
    static INDEX: LazyLock<HashMap<&'static str, (&'static str, &'static Definition)>> =
        LazyLock::new(|| {
            let mut map = HashMap::with_capacity(TOOLS.len());
            for (tool, definition) in TOOLS.iter().rev() {
                map.insert(*tool, (*tool, definition));
            }
            map
        });
    INDEX.get(name).copied()
}

fn is_alias(server: &str) -> bool {
    SERVER_ALIASES
        .iter()
        .any(|alias| alias.eq_ignore_ascii_case(server))
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// Drops a trailing ` completed`.
pub(crate) fn without_completed(label: &str) -> &str {
    let end = label.trim_end();
    for word in ["complete", "completed"] {
        let Some(at) = end.len().checked_sub(word.len()) else {
            continue;
        };
        let Some((head, tail)) = end.split_at_checked(at) else {
            continue;
        };
        if tail.eq_ignore_ascii_case(word) && head.ends_with(char::is_whitespace) {
            return head.trim();
        }
    }
    label.trim()
}

/// The Vanish tool a raw tool name stands for, across the providers' spellings.
pub(crate) fn tool_id(name: &str) -> Option<&'static str> {
    let label = without_completed(name);
    // `mcp__server__tool`
    if let Some(rest) = strip_prefix_ci(label, "mcp__")
        && let Some(at) = rest.get(1..).and_then(|tail| tail.find("__"))
    {
        let (server, tool) = (&rest[..at + 1], &rest[at + 3..]);
        if !tool.is_empty() {
            return is_alias(server).then(|| known(tool)).flatten().map(|k| k.0);
        }
    }
    // `vanish.tool`, `vanish · tool`
    for server in ["vanish-direct", "vanish_direct", "vanish"] {
        let Some(rest) = strip_prefix_ci(label, server) else {
            continue;
        };
        let tool = rest
            .strip_prefix(['.', ':', '/'])
            .or_else(|| rest.trim_start().strip_prefix('·').map(str::trim_start));
        if let Some(tool) = tool.filter(|tool| !tool.is_empty()) {
            return known(tool).map(|k| k.0);
        }
    }
    known(prefixed_tool(label).unwrap_or(label)).map(|k| k.0)
}

/// `[mcp__]vanish__tool` and its spellings.
fn prefixed_tool(label: &str) -> Option<&str> {
    let rest = strip_prefix_ci(label, "mcp")
        .and_then(|rest| {
            let after = rest.strip_prefix(['-', '_'])?;
            Some(after.strip_prefix(['-', '_']).unwrap_or(after))
        })
        .unwrap_or(label);
    let rest = strip_prefix_ci(rest, "vanish")?;
    let tool = rest
        .strip_prefix("__")
        .or_else(|| rest.strip_prefix(['-', '_', '.', ':', '/', ' ']))?;
    (!tool.is_empty()).then_some(tool)
}

fn object_of(value: Option<&Value>) -> Option<&Map<String, Value>> {
    value.and_then(Value::as_object)
}

/// The definition for a call; an action tool takes the labels of its action.
pub(crate) fn definition(name: &str, input: &Value) -> Option<&'static Definition> {
    let id = tool_id(name)?;
    let fields = input.as_object();
    let nested = |key: &str| {
        fields.and_then(|f| {
            f.get(key)
                .filter(|v| !v.is_null())
                .or_else(|| object_of(f.get("args")).and_then(|a| a.get(key)))
        })
    };
    if id == "vanish_mcp_server_update"
        && fields.and_then(|f| f.get("server")) == Some(&Value::Null)
    {
        return Some(&MCP_SERVER_REMOVE);
    }
    if id == "vanish_thread_configure" && fields.is_some() && nested("modelSelection").is_none() {
        return known("vanish_thread_configuration").map(|k| k.1);
    }
    let action = fields.and_then(|f| f.get("action")).and_then(Value::as_str);
    let action_tool = action.and_then(|action| match id {
        "preview_act" => Some(format!("preview_{action}")),
        "vanish_queue" => Some(format!("vanish_queue_{action}")),
        "vanish_pending_request" => Some(format!("vanish_pending_request_{action}")),
        "vanish_thread_transfer" => match action {
            "fork" => Some("vanish_thread_fork".to_owned()),
            "merge_back" => Some("vanish_thread_merge_back".to_owned()),
            "status" => Some("vanish_thread_transfers".to_owned()),
            _ => None,
        },
        _ => None,
    });
    action_tool
        .and_then(|tool| known(&tool))
        .or_else(|| known(id))
        .map(|k| k.1)
}

/// The action used to group calls in a summary.
pub(crate) fn summary_action(name: &str, input: &Value) -> Option<&'static str> {
    let definition = definition(name, input)?;
    if tool_id(name) == Some("schedule_task")
        && let Some(fields) = input.as_object()
    {
        return Some(if fields.contains_key("scheduledTaskId") {
            "schedule-update"
        } else {
            "schedule-create"
        });
    }
    Some(definition.summary)
}

impl Definition {
    /// `Linking a pull request`, `Failed to link PR #12`.
    pub(crate) fn label(&self, status: Option<ToolStatus>, input: &Value) -> String {
        let verb = match status {
            Some(ToolStatus::Completed) => self.completed.to_owned(),
            Some(ToolStatus::Failed) => format!("Failed to {}", self.action.to_lowercase()),
            Some(ToolStatus::Declined) => format!("Declined to {}", self.action.to_lowercase()),
            Some(ToolStatus::Stopped) => format!("Stopped {}", self.running.to_lowercase()),
            _ => self.running.to_owned(),
        };
        let is_pr_action = matches!(
            self.summary,
            "link-pr" | "unlink-pr" | "watch-pr" | "unwatch-pr"
        );
        let number = (is_pr_action && self.takes_number)
            .then(|| pull_request_number(input))
            .flatten();
        match number {
            Some(number) => format!("{verb} PR #{number}"),
            None => format!("{verb} {}", self.object),
        }
    }
}

/// The address of the pull request a watch or link call was about: what
/// the tool answered, or what it was asked with. Calls about several have none.
pub(crate) fn pull_request_link(input: &Value, output: &Value) -> Option<String> {
    let url = |data: &Map<String, Value>| {
        data.get("url")
            .or_else(|| data.get("pullRequest")?.get("url"))
            .and_then(Value::as_str)
            .and_then(PullPage::parse)
            .map(|page| page.url)
    };
    loose(output, 0)
        .data
        .as_ref()
        .and_then(url)
        .or_else(|| input.as_object().and_then(url))
}

fn pull_request_number(data: &Value) -> Option<u64> {
    let url = data
        .get("url")
        .and_then(Value::as_str)
        .and_then(PullPage::parse)
        .map(|page| page.number);
    let number = url.or_else(|| {
        data.get("number").and_then(|n| {
            n.as_u64().or_else(|| {
                n.as_f64()
                    .filter(|f| f.fract() == 0.0 && *f > 0.0 && *f < 9e15)
                    .map(|f| f as u64)
            })
        })
    });
    number.filter(|&n| valid_number(n))
}

#[derive(Debug, Default)]
struct Loose {
    data: Option<Map<String, Value>>,
    failed: bool,
}

fn loose(value: &Value, depth: usize) -> Loose {
    if depth > 4 {
        return Loose::default();
    }
    match value {
        Value::String(text) => serde_json::from_str::<Value>(text)
            .map(|parsed| loose(&parsed, depth + 1))
            .unwrap_or_default(),
        Value::Array(blocks) => {
            let mut out = Loose::default();
            for block in blocks {
                let text = block
                    .get("text")
                    .filter(|t| !t.is_null())
                    .or_else(|| block.get("content").and_then(|c| c.get("text")));
                let inner = text
                    .and_then(|t| t.get("text"))
                    .filter(|t| !t.is_null())
                    .or(text);
                let Some(inner) = inner else { continue };
                let result = loose(inner, depth + 1);
                if out.data.is_none() {
                    out.data = result.data;
                }
                out.failed |= result.failed;
            }
            out
        }
        Value::Object(record) => {
            let flag = |key: &str| record.get(key) == Some(&Value::Bool(true));
            let failed = flag("isError")
                || flag("is_error")
                || record
                    .get("_tag")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.ends_with("Error") || t.ends_with("Failure"))
                || record.get("error").is_some_and(|e| !e.is_null());
            let content = ["structuredContent", "content"]
                .iter()
                .find_map(|key| record.get(*key).filter(|v| !v.is_null()));
            match content {
                Some(content) => {
                    let result = loose(content, depth + 1);
                    Loose {
                        data: result.data,
                        failed: failed || result.failed,
                    }
                }
                None => Loose {
                    data: Some(record.clone()),
                    failed,
                },
            }
        }
        _ => Loose::default(),
    }
}

/// The chat a finished call read, wrote to, started or stopped, and the environment it is in when
/// the call names one.
pub(crate) fn chat_of(
    name: &str,
    input: &Value,
    output: &Value,
) -> Option<(String, Option<String>)> {
    let id = tool_id(name)?;
    let reads = id == "vanish_thread_read";
    let acts = matches!(
        id,
        "vanish_thread_send"
            | "vanish_thread_send_attachments"
            | "vanish_thread_launch"
            | "vanish_thread_interrupt"
    );
    if !reads && !acts {
        return None;
    }
    let input = read_input(input);
    let result = super::output::envelope(output, reads);
    if result.failed && acts {
        return None;
    }
    let data = result.data.as_ref();
    let read = data.and_then(|data| object_of(data.get("thread")));
    let thread = if reads {
        text_of(input.as_ref(), "threadId").or_else(|| text_of(read, "threadId"))
    } else {
        text_of(data, "threadId")
    };
    let environment = text_of(input.as_ref(), "environmentId");
    Some((
        thread?.trim().to_owned(),
        environment.map(|id| id.trim().to_owned()),
    ))
}

fn loose_failed(value: &Value, depth: usize) -> bool {
    if depth > 4 {
        return false;
    }
    match value {
        Value::String(text) => {
            if !text
                .trim_start_matches(['\t', '\n', '\r', ' '])
                .starts_with(['{', '[', '"'])
            {
                return false;
            }
            serde_json::from_str::<Value>(text).is_ok_and(|parsed| loose_failed(&parsed, depth + 1))
        }
        Value::Array(blocks) => blocks.iter().any(|block| {
            let text = block
                .get("text")
                .filter(|t| !t.is_null())
                .or_else(|| block.get("content").and_then(|c| c.get("text")));
            let inner = text
                .and_then(|t| t.get("text"))
                .filter(|t| !t.is_null())
                .or(text);
            inner.is_some_and(|inner| loose_failed(inner, depth + 1))
        }),
        Value::Object(record) => {
            let flag = |key: &str| record.get(key) == Some(&Value::Bool(true));
            let failed = flag("isError")
                || flag("is_error")
                || record
                    .get("_tag")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.ends_with("Error") || t.ends_with("Failure"))
                || record.get("error").is_some_and(|e| !e.is_null());
            if failed {
                return true;
            }
            ["structuredContent", "content"]
                .iter()
                .find_map(|key| record.get(*key).filter(|v| !v.is_null()))
                .is_some_and(|content| loose_failed(content, depth + 1))
        }
        _ => false,
    }
}

/// MCP errors can come back as data from a call the provider reports complete.
pub(crate) fn result_failed(output: &Value) -> bool {
    loose_failed(output, 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Completed,
    Failed,
    Unfinished,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Call<'a> {
    pub input: &'a Value,
    pub output: &'a Value,
    pub outcome: Outcome,
}

struct Read {
    input: Option<Map<String, Value>>,
    output: Option<Map<String, Value>>,
    outcome: Outcome,
}

fn text_of<'a>(map: Option<&'a Map<String, Value>>, key: &str) -> Option<&'a str> {
    map?.get(key)?.as_str().filter(|v| trimmed(v).is_some())
}

/// Distinct ids, plus one for every call that names none.
fn entities(ids: &[Option<String>]) -> usize {
    let distinct: HashSet<&String> = ids.iter().flatten().collect();
    distinct.len() + ids.iter().filter(|id| id.is_none()).count()
}

fn count(n: usize, one: &str, other: &str) -> String {
    let form = if n == 1 { one } else { other };
    form.replace('#', &n.to_string())
}

fn read_input(value: &Value) -> Option<Map<String, Value>> {
    let input = loose(value, 0).data?;
    if input.get("toolName").is_some_and(Value::is_string) {
        return input.get("args").and_then(Value::as_object).cloned();
    }
    Some(input)
}

/// One clause for several calls of an own action, and how many of them failed.
#[allow(clippy::too_many_lines)]
pub(crate) fn summarize(action: &str, calls: &[Call<'_>]) -> (String, usize) {
    let results: Vec<Read> = calls
        .iter()
        .map(|call| {
            let result = loose(call.output, 0);
            Read {
                input: read_input(call.input),
                output: result.data,
                outcome: if result.failed {
                    Outcome::Failed
                } else {
                    call.outcome
                },
            }
        })
        .collect();
    let failed = results
        .iter()
        .filter(|c| c.outcome == Outcome::Failed)
        .count();
    let done = results.iter().any(|c| c.outcome == Outcome::Completed);
    let selected: Vec<&Read> = results
        .iter()
        .filter(|c| !done || c.outcome == Outcome::Completed)
        .collect();
    let n = selected.len();
    let ids = |key: &str| -> Vec<Option<String>> {
        selected
            .iter()
            .map(|c| {
                text_of(c.output.as_ref(), key)
                    .or_else(|| text_of(c.input.as_ref(), key))
                    .map(str::to_owned)
            })
            .collect()
    };
    let thread_ids = || -> Vec<Option<String>> {
        selected
            .iter()
            .map(|c| {
                let output = c.output.as_ref();
                text_of(output, "threadId")
                    .or_else(|| {
                        text_of(object_of(output.and_then(|o| o.get("thread"))), "threadId")
                    })
                    .or_else(|| text_of(c.input.as_ref(), "threadId"))
                    .map(str::to_owned)
            })
            .collect()
    };
    let pick = |done_one: &str, done_other: &str, tried_one: &str, tried_other: &str, n: usize| {
        if done {
            count(n, done_one, done_other)
        } else {
            count(n, tried_one, tried_other)
        }
    };
    // `# things`: the verb changes between done and tried.
    let things = |past: &str, verb: &str, one: &str, other: &str, n: usize| {
        if done {
            count(n, &format!("{past} # {one}"), &format!("{past} # {other}"))
        } else {
            count(
                n,
                &format!("Tried to {verb} # {one}"),
                &format!("Tried to {verb} # {other}"),
            )
        }
    };
    let times = |past: &str, verb: &str, n: usize| {
        if done {
            count(n, &format!("{past} # time"), &format!("{past} # times"))
        } else {
            count(
                n,
                &format!("Tried to {verb} # time"),
                &format!("Tried to {verb} # times"),
            )
        }
    };
    let by = |key: &str| entities(&ids(key));
    let threads = || entities(&thread_ids());
    let projects = || {
        entities(
            &selected
                .iter()
                .map(|c| {
                    text_of(c.output.as_ref(), "id")
                        .or_else(|| text_of(c.output.as_ref(), "projectId"))
                        .or_else(|| text_of(c.input.as_ref(), "projectId"))
                        .map(str::to_owned)
                })
                .collect::<Vec<_>>(),
        )
    };
    let servers = || {
        entities(
            &selected
                .iter()
                .map(|c| {
                    let input = c.input.as_ref();
                    let name = text_of(input, "name")?;
                    Some(format!(
                        "{}\n{}\n{name}",
                        text_of(input, "environmentId").unwrap_or_default(),
                        text_of(input, "projectId").unwrap_or_default()
                    ))
                })
                .collect::<Vec<_>>(),
        )
    };
    let label = match action {
        "delegate" => things("Delegated", "delegate", "task", "tasks", by("taskId")),
        "thread-interrupt" => pick(
            "Requested interrupts for # thread",
            "Requested interrupts for # threads",
            "Tried to interrupt # thread",
            "Tried to interrupt # threads",
            threads(),
        ),
        "workflow-stop" => pick(
            "Requested stops for # workflow",
            "Requested stops for # workflows",
            "Tried to stop # workflow",
            "Tried to stop # workflows",
            by("subagentId"),
        ),
        "task-cancel" => pick(
            "Requested cancellation of # task",
            "Requested cancellation of # tasks",
            "Tried to cancel # task",
            "Tried to cancel # tasks",
            by("taskId"),
        ),
        "schedule-create" => things(
            "Scheduled",
            "schedule",
            "task",
            "tasks",
            by("scheduledTaskId"),
        ),
        "schedule-update" => things(
            "Updated",
            "update",
            "scheduled task",
            "scheduled tasks",
            by("scheduledTaskId"),
        ),
        "schedule-delete" => pick(
            "Requested deletion of # scheduled task",
            "Requested deletion of # scheduled tasks",
            "Tried to delete # scheduled task",
            "Tried to delete # scheduled tasks",
            by("scheduledTaskId"),
        ),
        "schedule-run" => pick(
            "Requested # scheduled task run",
            "Requested # scheduled task runs",
            "Tried to request # scheduled task run",
            "Tried to request # scheduled task runs",
            n,
        ),
        "thread-fork" => pick(
            "Requested # thread fork",
            "Requested # thread forks",
            "Tried to request # thread fork",
            "Tried to request # thread forks",
            n,
        ),
        "thread-merge" => pick(
            "Requested # context merge",
            "Requested # context merges",
            "Tried to request # context merge",
            "Tried to request # context merges",
            n,
        ),
        "thread-update" => things("Updated", "update", "thread", "threads", threads()),
        "queue-read" => things(
            "Read",
            "read",
            "queued message",
            "queued messages",
            by("queuedRunId"),
        ),
        "queue-edit" => things(
            "Edited",
            "edit",
            "queued message",
            "queued messages",
            by("queuedRunId"),
        ),
        "queue-cancel" => pick(
            "Requested cancellation of # queued run",
            "Requested cancellation of # queued runs",
            "Tried to cancel # queued run",
            "Tried to cancel # queued runs",
            by("queuedRunId"),
        ),
        "queue-reorder" => things(
            "Reordered",
            "reorder",
            "queued run",
            "queued runs",
            by("queuedRunId"),
        ),
        "queue-steer" => pick(
            "Requested steering with # queued message",
            "Requested steering with # queued messages",
            "Tried to steer with # queued message",
            "Tried to steer with # queued messages",
            by("queuedRunId"),
        ),
        "question-read" => things(
            "Read",
            "read",
            "pending question request",
            "pending question requests",
            by("requestId"),
        ),
        "question-respond" => things(
            "Answered",
            "answer",
            "pending question request",
            "pending question requests",
            by("requestId"),
        ),
        "secret-request" => things("Asked for", "ask for", "secret", "secrets", n),
        "worktree-handoff" => things(
            "Handed off to",
            "hand off to",
            "worktree",
            "worktrees",
            by("worktreePath"),
        ),
        "project-read" => things("Read", "read", "project", "projects", projects()),
        "project-create" => things("Registered", "register", "project", "projects", projects()),
        "project-update" => things("Updated", "update", "project", "projects", projects()),
        "project-delete" => things("Deleted", "delete", "project", "projects", projects()),
        "project-clone" => things("Cloned", "clone", "repository", "repositories", by("cwd")),
        "attachment-prepare" => things(
            "Prepared",
            "prepare",
            "attachment upload",
            "attachment uploads",
            by("attachmentId"),
        ),
        "attachment-discard" => things(
            "Discarded",
            "discard",
            "pending attachment",
            "pending attachments",
            by("attachmentId"),
        ),
        "watch-pr" => things("Watching", "watch", "pull request", "pull requests", n),
        "unwatch-pr" => things(
            "Stopped watching",
            "stop watching",
            "pull request",
            "pull requests",
            n,
        ),
        "list-prs" if n == 1 => pick(
            "Checked linked pull requests",
            "",
            "Tried to check linked pull requests",
            "",
            n,
        ),
        "list-prs" => times(
            "Checked linked pull requests",
            "check linked pull requests",
            n,
        ),
        "html-preview" => things("Previewed", "preview", "HTML page", "HTML pages", n),
        "html-render" => things("Rendered", "render", "HTML page", "HTML pages", n),
        "send-to-user" => things("Sent", "send", "message", "messages", n),
        "tool-search" => times("Searched Vanish tools", "search Vanish tools", n),
        "thread-list" => times("Listed threads", "list threads", n),
        "task-status" => times("Checked task status", "check task status", n),
        "review-guide" => times("Read the review guide", "read the review guide", n),
        "background-wait" => times("Updated background waits", "update background waits", n),
        "schedule-list" => times("Listed scheduled tasks", "list scheduled tasks", n),
        "thread-configuration" => times(
            "Checked thread configuration",
            "check thread configuration",
            n,
        ),
        "thread-configure" => times("Set thread model", "set thread model", n),
        "thread-search" => times("Searched threads", "search threads", n),
        "thread-transfers" => times("Checked thread transfers", "check thread transfers", n),
        "thread-organize" => times("Organized threads", "organize threads", n),
        "queue-list" => times("Listed queued messages", "list queued messages", n),
        "question-list" => times("Listed pending questions", "list pending questions", n),
        "worktree-list" => times("Listed workspace branches", "list workspace branches", n),
        "worktree-status" => times("Checked worktree status", "check worktree status", n),
        "project-list" => times("Listed projects", "list projects", n),
        "environment-read" => times(
            "Checked environment preferences",
            "check environment preferences",
            n,
        ),
        "environment-update" => times(
            "Updated environment preferences",
            "update environment preferences",
            n,
        ),
        "mcp-server-list" => times("Checked MCP servers", "check MCP servers", n),
        "mcp-server-update" => things("Set up", "set up", "MCP server", "MCP servers", servers()),
        "mcp-server-remove" => things("Removed", "remove", "MCP server", "MCP servers", servers()),
        "environment-links" => times("Listed linked environments", "list linked environments", n),
        "browser" => times("Used browser", "use browser", n),
        "device" => times("Used device controls", "use device controls", n),
        "capabilities" => times(
            "Checked orchestration capabilities",
            "check orchestration capabilities",
            n,
        ),
        "thread-read" | "thread-wait" => {
            let (past, verb) = if action == "thread-read" {
                ("Read", "read")
            } else {
                ("Waited on", "wait on")
            };
            let all = thread_ids();
            if all.iter().all(Option::is_some) {
                things(past, verb, "thread", "threads", entities(&all))
            } else {
                times(&format!("{past} threads"), &format!("{verb} threads"), n)
            }
        }
        "thread-send" => {
            let messages = entities(
                &selected
                    .iter()
                    .map(|c| text_of(c.output.as_ref(), "messageId").map(str::to_owned))
                    .collect::<Vec<_>>(),
            );
            let all = thread_ids();
            let distinct = all.iter().collect::<HashSet<_>>().len();
            let to = count(distinct, "# thread", "# threads");
            if !all.iter().all(Option::is_some) {
                things("Sent", "send", "message", "messages", messages)
            } else if messages == distinct && messages > 1 {
                pick(
                    "Sent messages to # thread",
                    "Sent messages to # threads",
                    "Tried to send messages to # thread",
                    "Tried to send messages to # threads",
                    distinct,
                )
            } else {
                format!(
                    "{} to {to}",
                    things("Sent", "send", "message", "messages", messages)
                )
            }
        }
        "thread-create" => {
            let mut created = HashSet::new();
            let known = done
                && results
                    .iter()
                    .filter(|c| c.outcome == Outcome::Completed)
                    .all(|c| {
                        let output = c.output.as_ref();
                        let listed = output
                            .and_then(|o| o.get("threads"))
                            .and_then(Value::as_array);
                        let entries: Vec<Option<&Map<String, Value>>> = match listed {
                            Some(list) => list.iter().map(Value::as_object).collect(),
                            None => vec![output],
                        };
                        entries.into_iter().all(|thread| {
                            if thread.and_then(|t| t.get("status")).and_then(Value::as_str)
                                == Some("rolled_back")
                            {
                                return true;
                            }
                            text_of(thread, "threadId").is_some_and(|id| {
                                created.insert(id.to_owned());
                                true
                            })
                        })
                    });
            if known {
                count(created.len(), "Created # thread", "Created # threads")
            } else {
                count(
                    n,
                    "Requested thread creation # time",
                    "Requested thread creation # times",
                )
            }
        }
        "attachment-send" => {
            let mut messages: Vec<(Option<&str>, &Read)> = Vec::new();
            for &call in &selected {
                let id = text_of(call.output.as_ref(), "messageId");
                match messages.iter_mut().find(|(m, _)| m.is_some() && *m == id) {
                    Some(slot) => slot.1 = call,
                    None => messages.push((id, call)),
                }
            }
            let lengths: Vec<usize> = messages
                .iter()
                .map(|(_, c)| {
                    c.input
                        .as_ref()
                        .and_then(|i| i.get("attachments"))
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len)
                })
                .collect();
            let attachments: usize = lengths.iter().sum();
            let counts_known = lengths.iter().all(|&l| l > 0);
            let all = thread_ids();
            let distinct = all.iter().collect::<HashSet<_>>().len();
            let sent = things("Sent", "send", "attachment", "attachments", attachments);
            if all.iter().all(Option::is_some) {
                let to = count(distinct, "# thread", "# threads");
                if counts_known {
                    format!("{sent} to {to}")
                } else {
                    format!(
                        "{} to {to}",
                        if done {
                            "Sent attachments"
                        } else {
                            "Tried to send attachments"
                        }
                    )
                }
            } else if counts_known {
                sent
            } else {
                times("Sent attachments", "send attachments", n)
            }
        }
        "link-pr" | "unlink-pr" => {
            let (key, past, verb) = if action == "link-pr" {
                ("linkedCount", "Linked", "link")
            } else {
                ("unlinkedCount", "Unlinked", "unlink")
            };
            let total = selected.iter().try_fold(0_usize, |total, call| {
                if let Some(reported) = call
                    .output
                    .as_ref()
                    .and_then(|o| o.get(key))
                    .and_then(Value::as_u64)
                {
                    return Some(total + usize::try_from(reported).unwrap_or_default());
                }
                let single = call
                    .input
                    .as_ref()
                    .is_some_and(|i| i.contains_key("url") || i.contains_key("number"));
                single.then_some(total + 1)
            });
            match total {
                Some(total) => things(past, verb, "pull request", "pull requests", total),
                None if done => format!("{past} pull requests"),
                None => format!("Tried to {verb} pull requests"),
            }
        }
        _ => String::new(),
    };
    (label, failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_pull_row_uses_the_returned_page_then_the_requested_one() {
        let requested = "https://code.test/Acme/Kit/pull/42";
        let returned = "https://forge.test:3000/Tea/Acme/Kit/pulls/7";
        let input = json!({ "url": format!("{requested}/checks") });
        let output = json!({ "structuredContent": { "pullRequest": { "url": returned } } });
        assert_eq!(
            pull_request_link(&input, &output).as_deref(),
            Some(returned)
        );
        assert_eq!(
            pull_request_link(&input, &Value::Null).as_deref(),
            Some(requested)
        );
        assert_eq!(
            pull_request_number(&json!({ "url": format!("{returned}/files#r1") })),
            Some(7)
        );
        let invalid = json!({ "url": "https://me:secret@forge.test/Acme/Kit/pulls/7" });
        assert_eq!(pull_request_link(&invalid, &Value::Null), None);
        assert_eq!(pull_request_number(&invalid), None);
        assert_eq!(pull_request_number(&json!({ "number": 0 })), None);
        assert_eq!(pull_request_number(&json!({ "number": 1_u64 << 53 })), None);
    }
}
