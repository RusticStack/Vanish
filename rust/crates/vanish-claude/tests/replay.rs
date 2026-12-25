//! Plays every recorded Claude transcript through the worker (with the fake SDK) and compares the
//! events with those recorded for it (`fixtures/adapter`).

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers fail by panicking"
)]

mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Map, Value, json};
use vanish_claude::event::{
    Channel, Event, FailureClass, FileOperation, RequestKind, Status, ToolDetail,
};
use vanish_claude::{Claude, Decision, PermissionMode, SessionOptions, SessionStart};

/// Needs a restart, so it was not recorded; see the test of its own below.
const UNRECORDED: &str = "claude_subagent_resume_after_restart";

/// In the recorded items a turn that another session or a background task started comes after the
/// user's queued turn; these events arrive in the order the CLI produced them.
const REORDERED: [&str; 2] = [
    "claude_background_wake_before_queued_prompt",
    "claude_compact_after_peer_turn",
];

/// Item types the orchestrator produces, not the provider.
const ORCHESTRATION: [&str; 5] = [
    "user_message",
    "checkpoint",
    "run_interrupt_request",
    "run_interrupt_result",
    "notification",
];

#[derive(Default)]
struct Thread(Vec<(String, Value)>);

impl Thread {
    fn put(&mut self, key: &str, item: Value) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, existing)) => *existing = item,
            None => self.0.push((key.to_owned(), item)),
        }
    }
}

/// Folds events into items the way a timeline would.
#[derive(Default)]
struct Timeline {
    /// By parent tool id; `None` is the main thread.
    threads: Vec<(Option<String>, Thread)>,
    turns: Vec<&'static str>,
    /// The task of each `Agent` or resume call.
    launches: BTreeMap<String, String>,
    /// What the program reported about its background work, in order.
    background: Vec<String>,
    /// The prompts and steers the program said it started on, or dropped.
    prompts: Vec<(String, bool)>,
    /// Turns the program began itself while a sent prompt was still unanswered.
    other_turns: usize,
    /// Processes that said they had started.
    starts: usize,
}

impl Timeline {
    fn thread(&mut self, parent: Option<String>) -> &mut Thread {
        let at = self
            .threads
            .iter()
            .position(|(p, _)| *p == parent)
            .unwrap_or_else(|| {
                self.threads.push((parent, Thread::default()));
                self.threads.len() - 1
            });
        &mut self.threads[at].1
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::PromptState { uuid, read, .. } => self.prompts.push((uuid, read)),
            Event::OtherTurn => self.other_turns += 1,
            Event::Started => self.starts += 1,
            Event::BackgroundTask(task) => self.background.push(format!(
                "{} {} {}",
                task.task_type,
                name_of(task.status),
                task.description
            )),
            Event::BackgroundTasks(tasks) => {
                self.background.push(format!("running: {}", tasks.len()));
            }
            Event::Delta {
                id,
                parent,
                channel,
                text,
            } => {
                let thread = self.thread(parent);
                let key = id.clone();
                let so_far = thread
                    .0
                    .iter()
                    .find(|(k, _)| *k == key)
                    .and_then(|(_, v)| v["text"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                thread.put(&key, block(channel, &(so_far + &text), Status::Running));
            }
            Event::Block {
                id,
                parent,
                channel,
                text,
                status,
            } => {
                self.thread(parent).put(&id, block(channel, &text, status));
            }
            Event::Tool(tool) => {
                let mut item = tool_item(&tool.name, &tool.input, &tool.detail, tool.status);
                if let Some(source) = &tool.source {
                    item["title"] = json!(tool.title);
                    item["toolSource"] =
                        json!({ "key": source.key, "name": source.name, "kind": "integration" });
                    if let Some(url) = &source.icon_url {
                        let icon = json!({ "_tag": "themed-logo", "logoUrl": url });
                        item["toolSource"]["icon"] = icon.clone();
                        item["toolIcon"] = icon;
                    }
                }
                // A tool a subagent asked about is shown where it first appeared.
                self.thread(tool.parent).put(&tool.id, item);
            }
            Event::Permission(request) => {
                let item = json!({
                    "type": "approval_request",
                    "requestKind": match request.kind {
                        RequestKind::Command => "command",
                        RequestKind::FileRead => "file-read",
                        RequestKind::FileChange => "file-change",
                    },
                    "prompt": request.prompt,
                });
                self.thread(None)
                    .put(&format!("permission:{}", request.id), item);
            }
            Event::Retry { .. } => {
                // The failure row appears with the first retry and is filled in at the end.
                let key = format!("error:{}", self.turns.len() + 1);
                if !self.thread(None).0.iter().any(|(k, _)| *k == key) {
                    self.thread(None).put(&key, json!({ "type": "error" }));
                }
            }
            Event::Subagent(subagent) => {
                if let Some(tool) = &subagent.tool_id {
                    self.launches.insert(tool.clone(), subagent.task_id.clone());
                }
                // A resumed subagent moves to where it was resumed.
                let thread = self.thread(None);
                if subagent.status == Status::Running {
                    thread
                        .0
                        .retain(|(k, v)| *k != subagent.task_id || v["status"] == "running");
                }
                let mut item = json!({
                    "type": "subagent",
                    "status": name_of(subagent.status),
                    "title": subagent.title,
                });
                for (key, value) in [
                    ("prompt", &subagent.prompt),
                    ("progress", &subagent.progress),
                    ("result", &subagent.result),
                ] {
                    if let Some(value) = value {
                        item[key] = json!(value);
                    }
                }
                self.thread(None).put(&subagent.task_id, item);
            }
            Event::Compaction {
                id,
                status,
                before_tokens,
                after_tokens,
            } => {
                let mut item = json!({ "type": "compaction", "status": name_of(status) });
                if let Some(before) = before_tokens {
                    item["beforeTokenCount"] = json!(before);
                }
                if let Some(after) = after_tokens {
                    item["afterTokenCount"] = json!(after);
                }
                self.thread(None).put(&id, item);
            }
            Event::Notice { id, message } => {
                self.thread(None)
                    .put(&id, json!({ "type": "system_notice", "message": message }));
            }
            Event::TurnEnd {
                status, failure, ..
            } => {
                self.turns.push(name_of(status));
                if failure.is_none() {
                    let key = format!("error:{}", self.turns.len());
                    self.thread(None).0.retain(|(k, _)| *k != key);
                }
                if let Some(failure) = failure {
                    let class = match failure.class {
                        FailureClass::UsageLimit => "usage_limit",
                        FailureClass::Provider => "provider_error",
                        FailureClass::Transport => "transport_error",
                    };
                    let key = format!("error:{}", self.turns.len());
                    let item = json!({ "type": "error", "class": class, "message": failure.message, "code": failure.code });
                    self.thread(None).put(&key, item);
                }
            }
            _ => {}
        }
    }
}

fn name_of(status: Status) -> &'static str {
    match status {
        Status::Running => "running",
        Status::Completed => "completed",
        Status::Failed => "failed",
        Status::Interrupted => "interrupted",
        Status::Cancelled => "cancelled",
    }
}

fn block(channel: Channel, text: &str, status: Status) -> Value {
    let kind = match channel {
        Channel::Text => "assistant_message",
        Channel::Thinking => "reasoning",
    };
    json!({ "type": kind, "status": name_of(status), "text": text })
}

fn tool_item(name: &str, input: &Value, detail: &ToolDetail, status: Status) -> Value {
    let mut item = Map::new();
    item.insert("status".into(), json!(name_of(status)));
    let kind = match detail {
        ToolDetail::Command {
            command,
            description,
            output,
            exit_code,
        } => {
            item.insert("input".into(), json!(command));
            if let Some(description) = description {
                item.insert("description".into(), json!(description));
            }
            if let Some(output) = output {
                item.insert("output".into(), json!(output));
            }
            if let Some(code) = exit_code {
                item.insert("exitCode".into(), json!(code));
            }
            "command_execution"
        }
        ToolDetail::FileChange {
            path,
            operation,
            diff,
        } => {
            item.insert("fileName".into(), json!(path));
            if let Some(diff) = diff {
                item.insert("diffStr".into(), json!(diff));
            }
            if let Some(operation) = operation {
                let name = match operation {
                    FileOperation::Create => "create",
                    FileOperation::Edit => "edit",
                };
                item.insert("operation".into(), json!(name));
            }
            "file_change"
        }
        ToolDetail::WebSearch {
            patterns,
            results,
            output,
        } => {
            item.insert("patterns".into(), json!(patterns));
            let results: Vec<Value> = results
                .iter()
                .map(|r| json!({ "title": r.title, "url": r.url }))
                .collect();
            item.insert("results".into(), json!(results));
            if let Some(output) = output {
                item.insert("output".into(), json!(output));
            }
            "web_search"
        }
        ToolDetail::Other { output } => {
            item.insert("toolName".into(), json!(name));
            item.insert("input".into(), input.clone());
            if let Some(output) = output {
                item.insert("output".into(), output.clone());
            }
            "dynamic_tool"
        }
    };
    item.insert("type".into(), json!(kind));
    Value::Object(item)
}

/// The fields of an adapter item that describe provider behaviour.
fn comparable(item: &Value) -> Value {
    let keys: &[&str] = match item["type"].as_str().unwrap_or_default() {
        "assistant_message" | "reasoning" => &["status", "text"],
        "command_execution" => &["status", "input", "description", "output", "exitCode"],
        "file_change" => &["status", "fileName", "diffStr", "operation"],
        "web_search" => &["status", "patterns", "results", "output"],
        "dynamic_tool" => &["status", "toolName", "input", "output"],
        "approval_request" => &["requestKind", "prompt"],
        "subagent" => &["status", "title", "prompt", "progress", "result"],
        "compaction" => &["status", "beforeTokenCount", "afterTokenCount"],
        "system_notice" => &["message"],
        "error" => {
            let failure = &item["failure"];
            return json!({ "type": "error", "class": failure["class"], "message": failure["message"], "code": failure["code"] });
        }
        _ => &[],
    };
    let mut kept: Map<String, Value> = keys
        .iter()
        .filter_map(|key| {
            Some((
                (*key).to_owned(),
                item.get(key).filter(|v| !v.is_null())?.clone(),
            ))
        })
        .collect();
    kept.insert("type".into(), item["type"].clone());
    // Only integrations get a title from the provider.
    if !item["toolSource"].is_null() {
        for key in ["title", "toolSource", "toolIcon"] {
            kept.insert(key.into(), item[key].clone());
        }
    }
    Value::Object(kept)
}

/// The recording dropped these keys wherever they appeared, ids and times being ours to make.
fn strip_ids(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for key in [
                "id",
                "threadId",
                "runId",
                "messageId",
                "requestId",
                "createdAt",
                "updatedAt",
                "startedAt",
                "completedAt",
            ] {
                map.shift_remove(key);
            }
            map.values_mut().for_each(strip_ids);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_ids),
        _ => {}
    }
}

/// Text that names this machine's folders, or a reason read from settings files, is compared by
/// its start.
fn shortened(mut item: Value) -> Value {
    strip_ids(&mut item);
    for prefix in [
        "Claude could not authenticate.",
        "Asking about each action:",
    ] {
        if item["message"]
            .as_str()
            .is_some_and(|m| m.starts_with(prefix))
        {
            item["message"] = json!(prefix);
        }
    }
    item
}

async fn play(
    claude: &Claude,
    transcript: &std::path::Path,
    timeline: &mut Timeline,
) -> Vec<String> {
    let text = std::fs::read_to_string(transcript).expect("transcript");
    let entries: Vec<Value> = text
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_str(l).expect("json"))
        .collect();
    let mut problems = Vec::new();
    let opens = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e["frame"]["type"] == "query.open");
    for (segment, (at, open)) in opens.enumerate() {
        let recorded = &open["frame"]["options"];
        let field = |key: &str| recorded[key].as_str().map(str::to_owned);
        let start = match field("resume") {
            Some(id) => SessionStart::Resume {
                id,
                at: field("resumeSessionAt"),
            },
            None => SessionStart::New {
                id: field("sessionId").unwrap_or_default(),
            },
        };
        let segment = segment.to_string();
        let path = transcript.display().to_string();
        let account = common::account(&[("VANISH_REPLAY", &path), ("VANISH_SEGMENT", &segment)]);
        let model = field("model").unwrap_or_default();
        let mut options = SessionOptions::new(account, "claude".into(), model, start);
        options.permission_mode = match recorded["permissionMode"].as_str() {
            Some("auto") => PermissionMode::Auto,
            Some("bypassPermissions") => PermissionMode::BypassPermissions,
            Some("dontAsk") => PermissionMode::DontAsk,
            _ => PermissionMode::Default,
        };
        options.tools = serde_json::from_value(recorded["tools"].clone()).ok();
        options.allowed_tools =
            serde_json::from_value(recorded["allowedTools"].clone()).unwrap_or_default();

        let rest = &entries[at + 1..];
        let outbound = |kind: &'static str| {
            rest.iter()
                .filter(move |e| e["type"] == "expect_outbound" && e["frame"]["type"] == kind)
        };
        let mut prompts = outbound("prompt.offer").map(|e| e["frame"]["message"].clone());
        let mut permissions = outbound("permission.response").map(|e| e["frame"]["result"].clone());
        let mut session = claude.open(options).await.expect("open");
        loop {
            let Some(event) = common::next(&mut session).await else {
                break;
            };
            match event {
                Event::Unknown { kind } if kind == "replay_prompt" => {
                    session
                        .send(prompts.next().expect("a recorded prompt"))
                        .await
                        .expect("send");
                }
                Event::Unknown { kind } if kind == "replay_done" => {}
                Event::Unknown { kind } if kind == "replay_interrupt" => {
                    session.interrupt().await.expect("interrupt");
                }
                Event::Unknown { kind } => problems.push(kind),
                Event::Closed { error } => {
                    problems.extend(error);
                    break;
                }
                Event::Permission(request) => {
                    let id = request.id;
                    timeline.apply(Event::Permission(request));
                    let recorded = permissions.next().expect("a recorded answer");
                    let decision = match (
                        recorded["behavior"].as_str(),
                        recorded["decisionClassification"].as_str(),
                    ) {
                        (Some("allow"), Some("user_permanent")) => Decision::AllowForSession,
                        (Some("allow"), _) => Decision::Allow,
                        _ if recorded["interrupt"] == true => Decision::Cancel,
                        _ => Decision::Deny { feedback: None },
                    };
                    session
                        .answer_permission(id, &decision)
                        .await
                        .expect("answer");
                }
                event => timeline.apply(event),
            }
        }
    }
    problems
}

/// After a restart the resumed subagent keeps its identity, and what it says stays its own.
#[tokio::test]
async fn a_subagent_resumed_after_a_restart_is_the_same_subagent() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let transcript = common::crate_dir()
        .join("tests/fixtures/transcripts")
        .join(UNRECORDED)
        .join("claude_transcript.ndjson");
    let mut timeline = Timeline::default();
    let problems = play(&claude, &transcript, &mut timeline).await;
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(timeline.turns, ["completed", "completed"]);

    let mut tasks: Vec<&String> = timeline.launches.values().collect();
    tasks.dedup();
    assert_eq!(tasks.len(), 1, "one task across both runs: {tasks:?}");

    let mut commands = 0;
    let mut own = String::new();
    let mut parent = String::new();
    for (launch, thread) in &timeline.threads {
        for (_, item) in &thread.0 {
            match launch {
                Some(tool) => {
                    assert!(timeline.launches.contains_key(tool), "{tool}");
                    commands += usize::from(item["type"] == "command_execution");
                    own.push_str(item["text"].as_str().unwrap_or_default());
                }
                None if item["type"] == "assistant_message" => {
                    parent.push_str(item["text"].as_str().unwrap_or_default());
                }
                None => {
                    if item["type"] == "subagent" {
                        assert_eq!(item["status"], "completed");
                    }
                }
            }
        }
    }
    assert_eq!(commands, 3);
    assert!(own.contains("is 1 line long"), "{own}");
    assert!(own.contains("Bug/edge case found and fixed"), "{own}");
    assert!(!parent.contains("Bug/edge case found"), "{parent}");
}

#[tokio::test]
async fn a_background_command_is_reported_as_the_program_reports_it() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let transcript = common::crate_dir()
        .join("tests/fixtures/transcripts")
        .join("claude_background_task_wake")
        .join("claude_transcript.ndjson");
    let mut timeline = Timeline::default();
    let problems = play(&claude, &transcript, &mut timeline).await;
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(
        timeline.background,
        [
            "running: 1",
            "local_bash running Background sleep test",
            "running: 0",
            "local_bash completed ",
        ]
    );
}

#[tokio::test]
async fn recorded_transcripts_give_the_adapters_items() {
    let fixtures = common::crate_dir().join("tests/fixtures/transcripts");
    let expected_dir = common::crate_dir().join("tests/fixtures/adapter");
    let claude = common::fake_worker(Duration::from_secs(60));
    let only = std::env::var("VANISH_ONLY").unwrap_or_default();
    let mut names: Vec<String> = std::fs::read_dir(&fixtures)
        .expect("fixtures")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| {
            fixtures.join(n).join("claude_transcript.ndjson").is_file()
                && n != UNRECORDED
                && n.contains(&only)
        })
        .collect();
    names.sort();

    let mut failures = BTreeMap::new();
    for name in &names {
        let mut timeline = Timeline::default();
        let problems = play(
            &claude,
            &fixtures.join(name).join("claude_transcript.ndjson"),
            &mut timeline,
        )
        .await;
        let expected: Value = serde_json::from_str(
            &std::fs::read_to_string(expected_dir.join(format!("{name}.json")))
                .expect("recorded adapter output"),
        )
        .expect("json");

        let mut want_main = Vec::new();
        let mut want_children = Vec::new();
        let mut want_turns = Vec::new();
        for thread in expected["threads"].as_array().expect("threads") {
            let items: Vec<Value> = thread["items"]
                .as_array()
                .expect("items")
                .iter()
                .filter(|i| !ORCHESTRATION.contains(&i["type"].as_str().unwrap_or_default()))
                .map(|i| shortened(comparable(i)))
                .collect();
            if thread["subagent"] == true {
                want_children.push(json!(items).to_string());
            } else {
                want_main.extend(items);
                // Rolling a turn back is the orchestrator's doing.
                let runs = thread["runs"]
                    .as_array()
                    .expect("runs")
                    .iter()
                    .filter_map(Value::as_str);
                want_turns.extend(
                    runs.map(|r| if r == "rolled_back" { "completed" } else { r })
                        .map(str::to_owned),
                );
            }
        }
        let mut got_main = Vec::new();
        let mut got_children = Vec::new();
        for (parent, thread) in timeline.threads {
            let items: Vec<Value> = thread
                .0
                .iter()
                .map(|(_, i)| {
                    shortened(comparable(&if i["type"] == "error" {
                        json!({ "type": "error", "failure": i })
                    } else {
                        i.clone()
                    }))
                })
                .collect();
            if parent.is_none() {
                got_main = items;
            } else {
                got_children.push(json!(items).to_string());
            }
        }
        want_children.retain(|c| c != "[]");
        want_children.sort();
        got_children.sort();

        if std::env::var_os("VANISH_DUMP").is_some() {
            println!(
                "got {got_main:#?}\n{got_children:#?}\nwant {want_main:#?}\n{want_children:#?}"
            );
        }
        // The orchestrator queues these turns behind the user's own, so only the order differs.
        if REORDERED.contains(&name.as_str()) {
            want_main.sort_by_key(Value::to_string);
            got_main.sort_by_key(Value::to_string);
        }
        let mut report = problems;
        for i in 0..want_main.len().max(got_main.len()) {
            if want_main.get(i) != got_main.get(i) {
                let show = |v: Option<&Value>| {
                    v.map_or_else(
                        || "nothing".to_owned(),
                        |v| v.to_string().chars().take(500).collect(),
                    )
                };
                report.push(format!(
                    "item {i}:\n    want {}\n    got  {}",
                    show(want_main.get(i)),
                    show(got_main.get(i))
                ));
                break;
            }
        }
        if want_children != got_children {
            report.push(format!(
                "subagent threads:\n    want {want_children:.600?}\n    got  {got_children:.600?}"
            ));
        }
        let turns: Vec<String> = timeline.turns.iter().map(|s| (*s).to_owned()).collect();
        if turns != want_turns {
            report.push(format!("turns: want {want_turns:?} got {turns:?}"));
        }
        if !report.is_empty() {
            failures.insert(name.clone(), report.join("\n  "));
        }
    }
    println!(
        "{} of {} transcripts match",
        names.len() - failures.len(),
        names.len()
    );
    for (name, why) in &failures {
        println!("{name}:\n  {why}");
    }
    assert!(failures.is_empty(), "{} transcripts differ", failures.len());
}

/// Each prompt the program echoes is reported read, once: a steer's record hangs on it.
#[tokio::test]
async fn a_prompt_is_reported_read_once() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let transcript = common::crate_dir()
        .join("tests/fixtures/transcripts")
        .join("claude_background_wake_before_queued_prompt")
        .join("claude_transcript.ndjson");
    let mut timeline = Timeline::default();
    let problems = play(&claude, &transcript, &mut timeline).await;
    assert_eq!(problems, Vec::<String>::new());
    let text = std::fs::read_to_string(&transcript).expect("transcript");
    let sent: Vec<String> = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| entry["frame"]["type"] == "prompt.offer")
        .filter_map(|entry| {
            entry["frame"]["message"]["uuid"]
                .as_str()
                .map(str::to_owned)
        })
        .collect();
    assert!(!sent.is_empty());
    let read: Vec<(String, bool)> = sent.into_iter().map(|uuid| (uuid, true)).collect();
    assert_eq!(timeline.prompts, read);
}

/// A turn another session or a background task began ends while the user's prompt waits: the
/// program names what it answers, so that turn's result is told apart from the prompt's.
#[tokio::test]
async fn the_end_of_another_turn_is_announced() {
    let claude = common::fake_worker(Duration::from_secs(60));
    for (name, others) in [
        ("claude_compact_after_peer_turn", 1),
        ("claude_background_wake_before_queued_prompt", 1),
        ("claude_compact_after_peer_turn_no_echo", 0),
        ("multi_turn", 0),
    ] {
        let transcript = common::crate_dir()
            .join("tests/fixtures/transcripts")
            .join(name)
            .join("claude_transcript.ndjson");
        let mut timeline = Timeline::default();
        let problems = play(&claude, &transcript, &mut timeline).await;
        assert_eq!(problems, Vec::<String>::new(), "{name}");
        assert_eq!(timeline.other_turns, others, "{name}");
        // Once for the process, though every turn opens with an init message.
        assert_eq!(timeline.starts, 1, "{name}");
    }
}
