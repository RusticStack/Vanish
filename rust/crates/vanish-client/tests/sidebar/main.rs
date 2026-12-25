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
use serde_json::Value;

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

/// Per kind of difference: how many, and the first one.
type Differences = BTreeMap<String, (u64, String)>;

fn compare(lines: &[String]) -> Differences {
    let mut different = Differences::new();
    for line in lines {
        let mut recorded: Value = serde_json::from_str(line).unwrap();
        // A group does not say how many pull requests it has; a thread's keep their check.
        for row in recorded["list"]["rows"].as_array_mut().unwrap() {
            if row["kind"] == "group" {
                row.as_object_mut().unwrap().remove("pullRequests");
            }
        }
        let case = Case::read(&recorded);
        let mut found = Vec::new();
        if let Some(early) = answer::changed_early(&case) {
            found.push(("changes_at".to_owned(), early));
        }
        for (part, ours) in answer::all(&case) {
            differences(part, &ours, &recorded[part], &mut found);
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
    assert!(lines.len() > 300, "{} cases", lines.len());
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
