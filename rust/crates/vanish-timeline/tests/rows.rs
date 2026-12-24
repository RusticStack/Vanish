//! Rows, row by row, against the recorded rows of the same chats.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use vanish_contracts::OrchestrationV2ThreadProjection as Projection;
use vanish_timeline::*;

fn iso(millis: i64) -> String {
    jiff::Timestamp::from_millisecond(millis)
        .unwrap()
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// `InProgress` as `inProgress`, `CircleAlert` as `circle-alert`.
fn camel(value: impl std::fmt::Debug) -> String {
    let name = format!("{value:?}");
    let mut chars = name.chars();
    chars
        .next()
        .map(|c| c.to_ascii_lowercase())
        .into_iter()
        .chain(chars)
        .collect()
}

fn kebab(value: impl std::fmt::Debug) -> String {
    let mut out = String::new();
    for c in format!("{value:?}").chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// The generator drops null and false.
fn clean(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(_, v)| !matches!(v, Value::Null | Value::Bool(false)))
                .map(|(k, v)| (k, clean(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|v| match v {
                    Value::Bool(false) => Value::Null,
                    other => clean(other),
                })
                .collect(),
        ),
        other => other,
    }
}

fn entry(timeline: &Timeline, e: &WorkEntry) -> Value {
    json!({
        "id": &*e.id,
        "label": &*e.label,
        "icon": kebab(e.icon),
        "tone": camel(e.tone),
        "status": e.status.map(camel),
        "failed": e.failed,
        "body": timeline.entry_detail(e),
    })
}

fn entries(timeline: &Timeline, list: &[std::sync::Arc<WorkEntry>]) -> Value {
    list.iter().map(|e| entry(timeline, e)).collect()
}

fn item_id(source: &Source) -> Value {
    serde_json::to_value(&source.item).unwrap()["id"].clone()
}

fn row(timeline: &Timeline, r: &Row) -> Value {
    let (kind, fields) = match &r.kind {
        RowKind::Message(m) => (
            "message",
            json!({
                "role": camel(m.role),
                "text": m.text(),
                "streaming": m.streaming,
                "showMeta": m.show_assistant_meta,
                "metaBelow": m.assistant_meta_below,
                "suppressEmpty": m.suppress_empty_response,
                "copy": m.show_copy_button,
                "copyStreaming": m.copy_streaming,
                "revert": m.revert_turn_count,
                "gNext": m.grouped_with_next,
                "gPrev": m.grouped_with_previous,
                "contSteer": m.continues_steer,
                "author": (m.role == Role::User).then_some(match m.author {
                    Author::You => "you",
                    Author::Agent => "agent",
                    Author::Vanish => "vanish",
                    Author::Automation => "automation",
                }),
                "delivery": m.delivery.map(camel),
            }),
        ),
        RowKind::AssistantMeta(m) => (
            "assistant-meta",
            json!({"copy": m.show_copy_button, "copyStreaming": m.copy_streaming}),
        ),
        RowKind::Work(w) => (
            "work",
            json!({
                "entries": entries(timeline, &w.entries),
                "expandedToolGroup": w.expanded_tool_group,
                "displayLabel": w.display_label.as_deref(),
            }),
        ),
        RowKind::WorkLive(w) => (
            "work-live",
            json!({
                "entry": entry(timeline, &w.entry),
                "label": &*w.label,
                "entries": entries(timeline, &w.entries),
                "groupId": &*w.group_id,
                "expanded": w.expanded,
                "active": w.active,
                "thought": w.thought.as_deref(),
            }),
        ),
        RowKind::WorkToggle(t) => (
            "work-toggle",
            json!({
                "runId": t.run_id.as_deref(),
                "groupId": &*t.group_id,
                "hiddenCount": t.hidden_count,
                "expanded": t.expanded,
                "summary": &*t.summary,
                "summaryKind": match t.summary_kind {
                    SummaryKind::Tool => "tone-tool".to_owned(),
                    kind => kebab(kind),
                },
                "icon": t.icon.as_ref().map(|_| true),
                "surface": t.surface.map(camel),
                "sourceKey": t.tool_source.as_ref().map(|s| s.key.to_string()),
                "hasFailure": t.has_failure,
            }),
        ),
        RowKind::Thinking(t) => (
            "thinking",
            json!({
                "label": t.label.as_deref(),
                "groupId": t.group_id.as_deref(),
                "expanded": t.expanded,
            }),
        ),
        RowKind::Working(w) => (
            "working",
            json!({
                "createdAt": w.started_at.map(iso),
                "agents": w.agents.as_ref().map(|a| json!({
                    "running": a.running, "groupId": &*a.group_id, "expanded": a.expanded,
                })),
                "compacting": w.compacting,
            }),
        ),
        RowKind::ViewedImages(images) => (
            "viewed-images",
            json!({"images": images.iter().map(|i| json!({
                "path": &*i.path,
                "pending": i.pending,
                "dimensions": i.dimensions.map(|(width, height)| json!({"width": width, "height": height})),
            })).collect::<Vec<_>>()}),
        ),
        RowKind::TurnFold(f) => (
            "turn-fold",
            json!({
                "foldId": &*f.fold_id,
                "label": &*f.label,
                "expanded": f.expanded,
                "agents": f.running_agents.map(|running| json!({"running": running})),
                "deferred": (!f.deferred_work_item_ids.is_empty())
                    .then(|| f.deferred_work_item_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>()),
            }),
        ),
        RowKind::AttemptFold(f) => (
            "attempt-fold",
            json!({
                "runId": &*f.run_id,
                "attemptId": &*f.attempt_id,
                "label": &*f.label,
                "expanded": f.expanded,
                "deferred": f.deferred_work_item_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
            }),
        ),
        RowKind::Compaction(c) => (
            "context-compaction",
            json!({
                "label": &*c.label,
                "tokens": c.token_counts.as_ref().map(|(b, a)| json!({"before": &**b, "after": &**a})),
                "active": c.active,
                "title": c.title.as_deref(),
                "compacted": c.compacted,
                "failed": c.failed,
                "failure": c.failure.as_deref(),
            }),
        ),
        RowKind::Event(e) => (
            "event",
            json!({
                "item": item_id(&e.source),
                "subagents": (!e.subagents.is_empty())
                    .then(|| e.subagents.iter().map(item_id).collect::<Vec<_>>()),
                "disclosure": e.agent_disclosure.as_ref().map(|d| json!({
                    "groupId": &*d.group_id, "count": d.count, "expanded": d.expanded,
                })),
                "summary": e.resource_summary,
                "stoppedBy": e.stopped_by.as_ref().map(|s| serde_json::to_value(&**s).unwrap()),
            }),
        ),
        RowKind::ProposedPlan(p) => (
            "proposed-plan",
            json!({"planId": &*p.plan_id, "status": camel(p.status)}),
        ),
        RowKind::HtmlRender(h) => (
            "html-render",
            json!({"render": {
                "attachmentId": &*h.attachment_id, "title": &*h.title, "height": h.height,
                "heights": (!h.heights.is_empty()).then_some(&h.heights),
                "pictures": (!h.pictures.is_empty()).then_some(h.pictures.len()),
            }}),
        ),
        RowKind::SentMessage(text) => ("sent-message", json!({"text": &**text})),
        RowKind::McpApp(a) => (
            "mcp-app",
            json!({"itemId": &*a.item_id, "revision": &*a.revision, "app": &*a.app}),
        ),
        RowKind::WorktreeSetup(_) => ("worktree-setup", json!({})),
    };
    let mut out = Map::new();
    out.insert("key".into(), Value::from(&*r.key));
    out.insert("kind".into(), kind.into());
    out.insert("cw".into(), r.continues_work_log.into());
    // The recordings hold this for some kinds only; for the rest it follows from
    // the items. Here every row carries it.
    let ordinal = |source: &Source| serde_json::to_value(&source.item).unwrap()["ordinal"].as_u64();
    let derived = match &r.kind {
        RowKind::Message(m) => Some(ordinal(&m.source)),
        RowKind::Work(w) => Some(w.entries.last().and_then(|e| ordinal(&e.source))),
        RowKind::WorkLive(w) => Some(w.entries.last().and_then(|e| ordinal(&e.source))),
        RowKind::Event(e) => Some(ordinal(e.subagents.last().unwrap_or(&e.source))),
        _ => None,
    };
    match derived {
        Some(wanted) => assert_eq!(r.history_end_ordinal, wanted, "history end of {}", r.key),
        None => {
            out.insert("end".into(), r.history_end_ordinal.into());
        }
    }
    out.extend(fields.as_object().unwrap().clone());
    clean(Value::Object(out))
}

fn timeline(projection: &Projection, view: &Value) -> Timeline {
    let strings = |key: &str| {
        view[key]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect()
    };
    let mut timeline = Timeline::new(Settings {
        time_zone: "Europe/London".into(),
        workspace_root: Some("/repo".into()),
        tool_call_visibility: match view["visibility"].as_str() {
            Some("zen") => ToolCallVisibility::Zen,
            Some("hideSuccessful") => ToolCallVisibility::HideSuccessful,
            Some("hideAll") => ToolCallVisibility::HideAll,
            _ => ToolCallVisibility::ShowAll,
        },
        ..Settings::default()
    })
    .unwrap();
    timeline.set_view(View {
        expanded_run_ids: strings("runs"),
        expanded_attempt_ids: strings("attempts"),
        expanded_group_ids: strings("groups"),
        revealed_message_id: None,
    });
    timeline.load_projection(projection);
    timeline
}

/// The first place two values differ.
fn difference(path: &str, expected: &Value, found: &Value) -> Option<String> {
    match (expected, found) {
        (Value::Object(a), Value::Object(b)) => a.keys().chain(b.keys()).find_map(|key| {
            difference(
                &format!("{path}.{key}"),
                a.get(key).unwrap_or(&Value::Null),
                b.get(key).unwrap_or(&Value::Null),
            )
        }),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .find_map(|(i, (a, b))| difference(&format!("{path}[{i}]"), a, b)),
        _ if expected == found => None,
        _ => {
            let short = |v: &Value| v.to_string().chars().take(200).collect::<String>();
            Some(format!(
                "{path}: want {} got {}",
                short(expected),
                short(found)
            ))
        }
    }
}

#[derive(Default)]
struct Report {
    /// The field that differed (without indices) to its count and first example.
    found: BTreeMap<String, (usize, String)>,
}

impl Report {
    fn add(&mut self, kind: &str, example: impl FnOnce() -> String) {
        self.found
            .entry(kind.to_owned())
            .or_insert_with(|| (0, example()))
            .0 += 1;
    }

    fn assert_empty(&self) {
        assert!(
            self.found.is_empty(),
            "{}",
            self.found
                .iter()
                .map(|(kind, (count, example))| format!("{count}x {kind}: {example}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

/// The original names the app with every thread.
fn plain_threads(value: &Value) -> Value {
    match value {
        Value::String(text) if text.contains("Vanish thread") => json!(
            text.replace("a Vanish thread", "a thread")
                .replace("Vanish thread", "thread")
        ),
        Value::Array(items) => items.iter().map(plain_threads).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| (key.clone(), plain_threads(value)))
            .collect(),
        other => other.clone(),
    }
}

fn compare_rows(report: &mut Report, name: &str, expected: &[Value], found: &[Value]) {
    let kinds = |rows: &[Value]| {
        rows.iter()
            .map(|r| {
                format!(
                    "{} {}",
                    r["kind"].as_str().unwrap(),
                    r["key"].as_str().unwrap()
                )
            })
            .collect::<Vec<_>>()
    };
    let (want, got) = (kinds(expected), kinds(found));
    if want != got {
        let at = want
            .iter()
            .zip(&got)
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| want.len().min(got.len()));
        let kind = |list: &[String]| {
            list.get(at)
                .map_or("end", |s| s.split(' ').next().unwrap())
                .to_owned()
        };
        report.add(
            &format!("rows: want {} got {}", kind(&want), kind(&got)),
            || {
                format!(
                    "{name} at {at}/{}: want {:?} got {:?}",
                    want.len(),
                    &want[at.saturating_sub(1)..want.len().min(at + 3)],
                    &got[at.saturating_sub(1).min(got.len())..got.len().min(at + 3)]
                )
            },
        );
        return;
    }
    for (index, (want, got)) in expected.iter().zip(found).enumerate() {
        if want != got {
            let path = difference("", want, got).unwrap_or_default();
            let field: String = path
                .split(':')
                .next()
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_ascii_digit())
                .collect();
            report.add(
                &format!("{}{field}", want["kind"].as_str().unwrap()),
                || format!("{name} row {index} {path}"),
            );
        }
    }
}

#[test]
fn rows_match_the_web_app() {
    let (cases, _) = common::cases();
    let mut report = Report::default();
    let mut compared = 0;
    for case in &cases {
        let projection: Projection = serde_json::from_value(case.projection.clone()).unwrap();
        for expected in case.expected["expected"].as_array().unwrap() {
            let view = &expected["view"];
            let timeline = timeline(&projection, view);
            let name = format!(
                "{} {}{}",
                case.name,
                view["visibility"].as_str().unwrap(),
                if view["groups"].as_array().is_some_and(|g| !g.is_empty())
                    || view["runs"].as_array().is_some_and(|g| !g.is_empty())
                {
                    " open"
                } else {
                    ""
                }
            );
            let found: Vec<Value> = timeline.rows().iter().map(|r| row(&timeline, r)).collect();
            let want: Vec<Value> = expected["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(plain_threads)
                .collect();
            let want = &want;
            compared += want.len();
            compare_rows(&mut report, &name, want, &found);

            // Every message that offers a way back has a checkpoint to go back to.
            for row in timeline.rows() {
                if let RowKind::Message(message) = &row.kind
                    && let Some(turn) = message.revert_turn_count
                    && timeline.rewind_target(u64::from(turn)).is_none()
                {
                    report.add("rewind target", || format!("{name}: {} to {turn}", row.key));
                }
            }
            let items = &projection.visible_turn_items;
            assert_eq!(timeline.item_count(), items.len(), "{name}");
            for item in items {
                let found = timeline.item(item.source_item_id.as_str());
                assert!(found.is_some_and(|found| found.item == item.item), "{name}");
            }

            let working = timeline.working();
            let got = clean(json!({
                "isWorking": working.is_working,
                "startedAt": working.started_at.map(iso),
                "runningRunId": working.running_run_id,
            }));
            if got != expected["working"] {
                report.add("working", || {
                    format!("{name}: want {} got {got}", expected["working"])
                });
            }
        }
    }
    println!("{} cases, {compared} rows", cases.len());
    report.assert_empty();
}

#[test]
fn diffs_background_work_and_tasks_match() {
    let (cases, _) = common::cases();
    let mut report = Report::default();
    for case in &cases {
        let projection: Projection = serde_json::from_value(case.projection.clone()).unwrap();
        let timeline = timeline(&projection, &json!({}));
        // The original reads a turn's answer from `messages`. A cut recording still
        // lists all of them, and one hand-written recording lists ids that none of
        // its items carry; the server writes both under one id.
        let item_ids: Vec<&Value> = case.projection["visibleTurnItems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| &row["item"]["messageId"])
            .collect();
        let whole = case.name.ends_with(" full")
            && case.projection["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "assistant")
                .all(|message| item_ids.contains(&&message["id"]));
        let mut check = |what: &str, want: Value, got: Value| {
            if let Some(path) = difference("", &want, &got) {
                report.add(what, || format!("{}: {path}", case.name));
            }
        };
        let diffs: Vec<Value> = timeline
            .turn_diffs()
            .iter()
            .map(|d| {
                json!({
                    "checkpointId": d.checkpoint_id,
                    "scopeId": d.scope_id,
                    "runId": d.run_id,
                    "checkpointTurnCount": d.turn_count,
                    "checkpointRef": d.checkpoint_ref,
                    "status": d.status,
                    "repositories": (!d.repositories.is_empty()).then(|| {
                        d.repositories.iter().map(|r| json!({
                            "scopeId": r.scope_id,
                            "name": r.name,
                            "repositoryPath": r.repository_path,
                            "cwd": r.cwd,
                            "relativePath": r.relative_path,
                            "files": serde_json::to_value(&r.files).unwrap(),
                            "filesTotal": serde_json::to_value(&r.files_total).unwrap(),
                            "baselineMissing": r.baseline_missing,
                        })).collect::<Vec<_>>()
                    }),
                    "files": serde_json::to_value(&d.files).unwrap(),
                    "filesTotal": serde_json::to_value(&d.files_total).unwrap(),
                    "assistantMessageId": d.assistant_message_id,
                    "completedAt": iso(d.completed_at),
                })
            })
            .collect();
        let mut want = case.expected["diffs"].clone();
        let mut got = clean(diffs.into());
        if !whole {
            for diff in [&mut want, &mut got]
                .into_iter()
                .flat_map(|list| list.as_array_mut().into_iter().flatten())
            {
                diff.as_object_mut().unwrap().remove("assistantMessageId");
            }
        }
        check("diffs", want, got);
        let background: Vec<Value> = timeline
            .background_work()
            .iter()
            .map(|t| {
                json!({
                    "taskId": t.task_id,
                    "kind": match t.kind {
                        BackgroundKind::Subagent => "subagent",
                        BackgroundKind::Command => "command",
                        BackgroundKind::Monitor => "monitor",
                        BackgroundKind::BackgroundTask => "background_task",
                    },
                    "description": t.description,
                    "runId": t.run_id,
                    "nativeItemId": t.native_item_id,
                    "childThreadId": t.child_thread_id,
                    "providerInstanceId": t.provider_instance_id,
                    "awaited": t.awaited,
                })
            })
            .collect();
        let mut want = case.expected["background"].clone();
        for task in want.as_array_mut().into_iter().flatten() {
            let task = task.as_object_mut().unwrap();
            task.retain(|key, _| {
                [
                    "taskId",
                    "kind",
                    "description",
                    "runId",
                    "nativeItemId",
                    "childThreadId",
                    "providerInstanceId",
                    "awaited",
                ]
                .contains(&key.as_str())
            });
        }
        check("background", want, clean(background.into()));
        let tasks = clean(timeline.latest_task_list().map_or(Value::Null, |list| {
            json!({
                "id": list.plan_id,
                "runId": list.run_id,
                "steps": serde_json::to_value(&list.steps).unwrap(),
                "explanation": list.explanation,
            })
        }));
        let mut want = case.expected["tasks"].clone();
        if let Some(plan) = want.as_object_mut() {
            plan.retain(|key, _| ["id", "runId", "steps", "explanation"].contains(&key.as_str()));
        }
        check("tasks", want, tasks);
    }
    report.assert_empty();
}

#[test]
fn clock_formats_match() {
    let (_, times) = common::cases();
    let timeline = |format| {
        Timeline::new(Settings {
            // The zone of the machine that recorded the fixture.
            time_zone: "Europe/London".into(),
            timestamp_format: format,
            ..Settings::default()
        })
        .unwrap()
    };
    let twelve = timeline(TimestampFormat::TwelveHour);
    let day = timeline(TimestampFormat::TwentyFourHour);
    for case in times.as_array().unwrap() {
        let millis = case[0].as_i64().unwrap();
        assert_eq!(twelve.format_time(millis), case[1].as_str().unwrap());
        assert_eq!(day.format_time(millis), case[2].as_str().unwrap());
        let tooltip = twelve.format_time_with_date(millis);
        assert_eq!(tooltip.split(", ").nth(1), case[3].as_str());
    }
}

/// Not in the recordings: the original opened its own pull request pages.
#[test]
fn pull_request_rows_link_to_github() {
    let (cases, _) = common::cases();
    let mut links = BTreeMap::new();
    for case in cases
        .iter()
        .filter(|case| case.name.starts_with("synthetic/") && case.name.ends_with(" full"))
    {
        let projection: Projection = serde_json::from_value(case.projection.clone()).unwrap();
        // The open view shows every line of work.
        for expected in case.expected["expected"].as_array().unwrap() {
            for row in timeline(&projection, &expected["view"]).rows() {
                if let RowKind::Work(work) = &row.kind {
                    for entry in &work.entries {
                        if let Some(link) = &entry.link {
                            links.insert(entry.label.to_string(), link.to_string());
                        }
                    }
                }
            }
        }
    }
    let labels: Vec<&str> = links.keys().map(String::as_str).collect();
    assert_eq!(
        labels,
        [
            "Checks passed on #12",
            "Failed to unlink PR #12",
            "Linked PR #12",
            "Stopped watching PR #12",
            "Watching PR #12",
        ],
        "{links:?}"
    );
    assert!(
        links
            .values()
            .all(|link| link == "https://github.com/o/r/pull/12"),
        "{links:?}"
    );
}

/// The server restores files only in a worktree of the chat's own, from a snapshot it has.
#[test]
fn files_go_back_only_where_the_server_restores_them() {
    const AT: &str = "2026-01-01T00:00:00.000Z";
    let scope = |id: &str, repository: Option<&str>| {
        let mut scope = json!({
            "id": id, "threadId": "t", "runId": null, "nodeId": "n", "parentScopeId": null,
            "providerThreadId": null, "kind": "root_run", "ordinalWithinParent": 0,
            "advancesAppRunCount": true, "cwd": "/work", "createdAt": AT,
        });
        if let Some(repository) = repository {
            scope["repositoryPath"] = repository.into();
        }
        scope
    };
    let snapshot = |scope: &str, turn: u64, run: Option<&str>, status: &str| {
        json!({
            "id": format!("{scope}-{turn}"), "threadId": "t", "scopeId": scope, "runId": run,
            "nodeId": "n", "parentCheckpointId": null, "ordinalWithinScope": turn,
            "appRunOrdinal": (scope == "root").then_some(turn), "ref": "r", "status": status,
            "files": [], "capturedAt": AT,
        })
    };
    let base = common::cases().0.swap_remove(0).projection;
    let back = |worktree: Option<&str>, own: &str, repository: &[(u64, Option<&str>, &str)]| {
        let mut projection = base.clone();
        projection["thread"]["worktreePath"] = worktree.into();
        projection["checkpointScopes"] = json!([scope("root", None), scope("repo", Some("/r"))]);
        let more = repository.iter();
        let more = more.map(|(turn, run, status)| snapshot("repo", *turn, *run, status));
        let all = std::iter::once(snapshot("root", 1, Some("one"), own)).chain(more);
        projection["checkpoints"] = all.collect();
        let mut timeline = Timeline::new(Settings::default()).unwrap();
        timeline.load_projection(&serde_json::from_value(projection).unwrap());
        timeline.rewind_target(1).unwrap().files
    };
    let folder = Some("/work");
    assert_eq!(back(folder, "ready", &[]), Some(RewindFiles::All));
    assert_eq!(back(None, "ready", &[]), None);
    assert_eq!(back(folder, "error", &[]), None);
    assert_eq!(back(folder, "missing", &[]), None);

    // The first snapshot from the target on: its own, or one from before a later run.
    let repositories = Some(RewindFiles::Repositories);
    let own = (1, Some("one"), "ready");
    assert_eq!(back(folder, "missing", &[own]), repositories);
    assert_eq!(back(None, "missing", &[own]), None);
    assert_eq!(back(folder, "missing", &[(3, None, "ready")]), repositories);
    assert_eq!(
        back(folder, "missing", &[(3, Some("three"), "ready")]),
        None
    );
    let lost = (2, Some("two"), "error");
    assert_eq!(back(folder, "missing", &[lost, (3, None, "ready")]), None);
}
