//! The recorded chats: `tests/fixtures/rows.jsonl.gz`.

// Each test binary uses a different part of this.
#![allow(dead_code)]

use std::io::{BufRead, BufReader};

use serde_json::Value;

pub struct Case {
    /// Which recording and which cut of it.
    pub name: String,
    pub projection: Value,
    pub expected: Value,
}

fn lines() -> impl Iterator<Item = Value> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rows.jsonl.gz");
    let file = std::fs::File::open(path).unwrap();
    BufReader::new(flate2::read::GzDecoder::new(file))
        .lines()
        .map(|line| serde_json::from_str(&vanish_recordings::renamed(&line.unwrap())).unwrap())
}

/// The recorded chat cut off part way, with the run of its last item still
/// working. Mirrors `cut` in the generator.
fn cut(base: &Value, length: usize) -> Value {
    let mut projection = base.clone();
    let rows = base["visibleTurnItems"].as_array().unwrap()[..length].to_vec();
    let last_id = rows[length - 1]["item"]["id"].clone();
    let run_id = rows[length - 1]["item"]["runId"].clone();
    let run = base["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|run| run["id"] == run_id)
        .unwrap();
    let ordinal = run["ordinal"].as_u64().unwrap();
    let live = |item: &mut Value| {
        if item["id"] != last_id {
            return;
        }
        item["status"] = "running".into();
        item["completedAt"] = Value::Null;
        if matches!(
            item["type"].as_str(),
            Some("assistant_message" | "reasoning")
        ) {
            item["streaming"] = true.into();
        }
    };
    let ids: Vec<&Value> = rows.iter().map(|row| &row["item"]["id"]).collect();
    let turn_items: Vec<Value> = base["turnItems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| ids.contains(&&item["id"]))
        .cloned()
        .map(|mut item| {
            live(&mut item);
            item
        })
        .collect();
    let mut visible = rows.clone();
    visible.iter_mut().for_each(|row| live(&mut row["item"]));
    projection["visibleTurnItems"] = visible.into();
    projection["turnItems"] = turn_items.into();
    projection["runs"] = base["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["ordinal"].as_u64().unwrap() <= ordinal)
        .cloned()
        .map(|mut r| {
            if r["id"] == run_id {
                r["status"] = "running".into();
                r["completedAt"] = Value::Null;
            }
            r
        })
        .collect::<Vec<_>>()
        .into();
    for thread in projection["providerThreads"].as_array_mut().unwrap() {
        thread
            .as_object_mut()
            .unwrap()
            .remove("pendingBackgroundTasks");
    }
    projection
}

/// Ids that name things of one chat, made unique per copy.
fn suffix_ids(value: &mut Value, suffix: &str) {
    match value {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                let names_one = matches!(
                    key.as_str(),
                    "id" | "runId"
                        | "nodeId"
                        | "rootNodeId"
                        | "parentNodeId"
                        | "attemptId"
                        | "activeAttemptId"
                        | "runAttemptId"
                        | "sourceItemId"
                        | "parentItemId"
                        | "messageId"
                        | "userMessageId"
                        | "providerTurnId"
                        | "requestId"
                        | "planId"
                        | "subagentId"
                        | "checkpointId"
                        | "childThreadId"
                );
                match value {
                    Value::String(text) if names_one => text.push_str(suffix),
                    _ => suffix_ids(value, suffix),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| suffix_ids(item, suffix)),
        _ => {}
    }
}

/// One long chat made of recorded ones, their runs renumbered in order.
pub fn join(chats: &[Value]) -> Value {
    let mut joined = chats[0].clone();
    let lists = [
        "runs",
        "attempts",
        "nodes",
        "providerTurns",
        "runtimeRequests",
        "plans",
        "checkpoints",
        "checkpointScopes",
        "turnItems",
        "visibleTurnItems",
    ];
    for list in lists {
        joined[list] = Value::Array(Vec::new());
    }
    let (mut run_base, mut item_base) = (0, 0);
    for (copy, chat) in chats.iter().enumerate() {
        let mut chat = chat.clone();
        let suffix = format!("-copy{copy}");
        for list in lists {
            suffix_ids(&mut chat[list], &suffix);
        }
        let shift = |value: &mut Value, base: u64| {
            if let Some(ordinal) = value["ordinal"].as_u64() {
                value["ordinal"] = (ordinal + base).into();
            }
        };
        let highest = |list: &Value, pointer: &str| {
            list.as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.pointer(pointer).and_then(Value::as_u64))
                .max()
                .unwrap_or(0)
        };
        let runs = highest(&chat["runs"], "/ordinal");
        let items = highest(&chat["visibleTurnItems"], "/item/ordinal");
        for run in chat["runs"].as_array_mut().into_iter().flatten() {
            shift(run, run_base);
        }
        for row in chat["visibleTurnItems"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            shift(&mut row["item"], item_base);
        }
        for item in chat["turnItems"].as_array_mut().into_iter().flatten() {
            shift(item, item_base);
        }
        run_base += runs + 1;
        item_base += items + 1;
        for list in lists {
            let more = chat[list].as_array().cloned().unwrap_or_default();
            joined[list].as_array_mut().unwrap().extend(more);
        }
    }
    joined
}

/// Every case, then the recorded clock formats.
pub fn cases() -> (Vec<Case>, Value) {
    let mut base = Value::Null;
    let mut cases = Vec::new();
    let mut times = Value::Null;
    for mut line in lines() {
        if let Some(found) = line.get_mut("base") {
            base = found.take();
        } else if let Some(found) = line.get_mut("times") {
            times = found.take();
        } else {
            let projection = match line.get("cut").and_then(Value::as_u64) {
                Some(length) => cut(&base, usize::try_from(length).unwrap()),
                None => base.clone(),
            };
            cases.push(Case {
                name: format!(
                    "{} {}",
                    line["test"].as_str().unwrap_or_default(),
                    line["name"].as_str().unwrap()
                ),
                projection,
                expected: line,
            });
        }
    }
    (cases, times)
}
