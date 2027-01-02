//! Compares what the sidebar lists, offers, finds and sends with recorded cases
//! (`fixtures/sidebar.jsonl.gz`): random servers and choices, picked so that every kind of row,
//! menu and move is among them. A line holds what goes in and, by part, what must come out.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step fails the test"
)]

mod answer;
mod case;
mod measure;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};

use flate2::read::GzDecoder;
use serde_json::{Value, json};
use vanish_client::sidebar::snooze::INDEFINITE;

use case::Case;

/// Every place where two values differ, with the way there.
fn differences(at: &str, ours: &Value, recorded: &Value, found: &mut Vec<(String, String)>) {
    match (ours, recorded) {
        (Value::Object(left), Value::Object(right)) => {
            let names = left
                .keys()
                .chain(right.keys().filter(|name| !left.contains_key(*name)));
            for name in names {
                let side = |side: &serde_json::Map<String, Value>| {
                    side.get(name).cloned().unwrap_or(Value::Null)
                };
                differences(&format!("{at}.{name}"), &side(left), &side(right), found);
            }
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => {
            for (place, (left, right)) in left.iter().zip(right).enumerate() {
                differences(&format!("{at}[{place}]"), left, right, found);
            }
        }
        _ if ours == recorded => {}
        _ => found.push((at.to_owned(), format!("ours {ours}\n  recorded {recorded}"))),
    }
}

/// A way without the places in lists, to count differences of one kind.
fn kind(at: &str) -> String {
    let mut kind = String::new();
    let mut is_place = false;
    for letter in at.chars() {
        match letter {
            '[' => is_place = true,
            ']' => is_place = false,
            _ if !is_place => kind.push(letter),
            _ => {}
        }
    }
    kind
}

/// What the recordings have beyond what this app shows.
const NOT_SHOWN: [&str; 10] = [
    "list.rows.serverLabel",
    "list.rows.branch",
    "list.rows.unread",
    "list.rows.pullRequests.stacked",
    "menus.groups.icon",
    "drags.drop.section",
    "drags.drop.group",
    "snooze.presets.id",
    "snooze.labels",
    "snooze.customs",
];

/// The original cleared a failure on reading it, and marked a completed parent done
/// while a child, command or goal was still active. Allow the corresponding status
/// only when that chat (or a member of its group) has the evidence for it.
fn after_reply(case: &Case, key: &Value) -> Option<&'static str> {
    use vanish_client::contracts::{
        OrchestrationV2ProviderGoalStatus as Goal, OrchestrationV2ShellThreadStatus as Status,
    };
    let chat = case::chat(key.as_str()?);
    let server = case
        .servers
        .iter()
        .find(|server| server.key == chat.server)?;
    let shell = server.chats.threads.get(&chat.thread)?;
    match shell.status {
        Status::Failed => Some("failed"),
        Status::Completed
            if shell
                .goal
                .as_ref()
                .and_then(Option::as_ref)
                .is_some_and(|g| g.status == Goal::Active) =>
        {
            Some("goal")
        }
        Status::Completed
            if shell.running_subagent_count.unwrap_or(0) > 0
                || shell.blocked_on_thread_wait == Some(true)
                || !shell.pending_background_tasks.is_empty() =>
        {
            Some("working")
        }
        _ => None,
    }
}

fn let_rows_say_more(case: &Case, ours: &Value, recorded: &mut Value) {
    let rows = ours["rows"].as_array().unwrap().iter();
    for (row, recorded) in rows.zip(recorded["rows"].as_array_mut().unwrap()) {
        if row["key"] != recorded["key"] || row["status"] == recorded["status"] {
            continue;
        }
        let Some(status) = row["status"].as_str() else {
            continue;
        };
        if row["kind"] == "group" {
            // The original also omitted requests and woken chats from group headings.
            if matches!(status, "action" | "woke")
                || case::items(&row["members"])
                    .iter()
                    .any(|key| after_reply(case, key) == Some(status))
            {
                recorded["status"] = json!(status);
            }
        } else if row["kind"] == "thread"
            && matches!(recorded["status"].as_str(), Some("none" | "done" | "woke"))
            && after_reply(case, &row["key"]) == Some(status)
        {
            recorded["status"] = json!(status);
            if matches!(status, "working" | "goal") {
                recorded["recedes"] = json!(recorded["open"] != true);
            }
        }
    }
}

/// Leaves in the lists of a case with projects as folders what both have to say alike: every chat
/// the original listed is still there and says the same. The rest is different on purpose, because
/// here folders are the usual list and there they were being tried out:
/// - a project lists its workspaces, and those their chats. A chat that a workspace hides is still
///   one of its chats;
/// - a pinned chat is in its project, also when that is closed;
/// - empty projects stay in the directory unless pinned or scoped. "No project" is last and has
///   the chats of projects that are gone, which were not listed at all;
/// - previews count hidden activity. The expanded list and the activity filters reach it;
/// - unsent chats are in the project they are for, and groups in the workspace of their chats.
fn keep_what_folders_share(ours: &mut Value, recorded: &mut Value) {
    let rows = ours["rows"].as_array().unwrap();
    let of_kind = |kind: &'static str| rows.iter().filter(move |row| row["kind"] == kind);
    let members = |row: &Value| row["members"].as_array().unwrap().clone();
    let is_closed = |row: &&Value| row["collapsed"] == true;
    let mut hidden: Vec<Value> = of_kind("group")
        .filter(is_closed)
        .flat_map(members)
        .collect();
    hidden.extend(of_kind("workspace").flat_map(members));
    let closed: Vec<&Value> = of_kind("folder").filter(is_closed).collect();
    let is_in_closed = |row: &Value| {
        closed.iter().any(|folder| match row["project"].as_str() {
            Some(project) => folder["key"] == format!("folder:{project}"),
            None => folder["title"] == "No project",
        })
    };
    let alike = |row: &Value| {
        let mut row = row.clone();
        for own in ["look", "jump", "group", "lastInGroup"] {
            row.as_object_mut().unwrap().remove(own);
        }
        row
    };
    let mut same = Vec::new();
    let mut listed = Vec::new();
    let threads = recorded["rows"].as_array().unwrap().iter();
    for wanted in threads.filter(|row| row["kind"] == "thread") {
        let row = rows.iter().find(|row| row["key"] == wanted["key"]);
        if row.is_some() || !hidden.contains(&wanted["key"]) && !is_in_closed(wanted) {
            same.push(row.map_or(Value::Null, alike));
            listed.push(alike(wanted));
        }
    }
    *ours = json!({ "rows": same });
    *recorded = json!({ "rows": listed });
}

/// Per kind of difference: how many, and the first one.
type Differences = BTreeMap<String, (u64, String)>;

fn compare(lines: &[String]) -> Differences {
    let mut different = Differences::new();
    for line in lines {
        let mut recorded: Value = serde_json::from_str(line).unwrap();
        for row in recorded["list"]["rows"].as_array_mut().unwrap() {
            // A group does not say how many pull requests it has; a thread's keep their check.
            if row["kind"] == "group" {
                row.as_object_mut().unwrap().remove("pullRequests");
            // A thread that sleeps without an end has no time to count down to.
            } else if row["wakesAt"] == INDEFINITE {
                row["wakesAt"] = Value::Null;
            }
        }
        let case = Case::read(&recorded);
        let mut found = Vec::new();
        if let Some(early) = answer::changed_early(&case) {
            found.push(("changes_at".to_owned(), early));
        }
        for (part, mut ours) in answer::all(&case) {
            let mut wanted = recorded[part].clone();
            if case.options.folders.is_some() {
                match part {
                    "list" => keep_what_folders_share(&mut ours, &mut wanted),
                    // Chats can be dragged beside folders too, and the next chat is the next of
                    // the new order.
                    "drags" | "after" => continue,
                    _ => {}
                }
            }
            if part == "list" {
                let_rows_say_more(&case, &ours, &mut wanted);
            }
            differences(part, &ours, &wanted, &mut found);
        }
        found.retain(|(at, _)| !NOT_SHOWN.contains(&kind(at).as_str()));
        for (at, difference) in found {
            let first = || format!("seed {}: {at}\n  {difference}", case.seed);
            let known = different.entry(kind(&at));
            known.or_insert_with(|| (0, first())).0 += 1;
        }
    }
    different
}

#[test]
fn the_sidebar_agrees_with_the_recorded_cases() {
    let recording = include_bytes!("../fixtures/sidebar.jsonl.gz");
    let lines = BufReader::new(GzDecoder::new(&recording[..])).lines();
    let lines: Vec<String> = lines.collect::<Result<_, _>>().unwrap();
    assert!(lines.len() > 260, "{} cases", lines.len());
    let parts: Vec<Differences> = std::thread::scope(|scope| {
        let workers: Vec<_> = lines
            .chunks(lines.len().div_ceil(4))
            .map(|part| scope.spawn(|| compare(part)))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });
    let mut different = Differences::new();
    for (kind, (count, example)) in parts.into_iter().flatten() {
        different.entry(kind).or_insert((0, example)).0 += count;
    }
    let differences: Vec<String> = different
        .iter()
        .map(|(kind, (count, example))| format!("{count} x {kind}\n  {example}"))
        .collect();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
