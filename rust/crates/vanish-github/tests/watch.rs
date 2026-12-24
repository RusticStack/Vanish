//! The watch against what `pullRequestWatch.ts` answered for the same random histories.

use serde::Deserialize;
use serde_json::{Value, json};
use vanish_github::model::{Check, Comment, MergeQueueRemoval, Mergeability};
use vanish_github::watch::{
    Change, Wake, WatchReading, WatchState, combine, end_message, evaluate, message,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    sequences: Vec<Sequence>,
    ends: Vec<Value>,
    combined: Value,
}

#[derive(Deserialize)]
struct Sequence {
    initial: WatchState,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    now: i64,
    detail: Detail,
    remarks: Option<Vec<Comment>>,
    next: WatchState,
    kinds: Vec<String>,
    exhausted: bool,
    message: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Detail {
    head_sha: Option<String>,
    checks: Vec<Check>,
    mergeability: Mergeability,
    viewer: Option<String>,
    author: Login,
    merge_queue_removal: Option<MergeQueueRemoval>,
}

#[derive(Deserialize)]
struct Login {
    login: String,
}

fn wire(wake: &Wake) -> Value {
    json!({
        "text": wake.text,
        "notification": {
            "source": { "kind": "monitor" },
            "outcome": wake.outcome,
            "summary": wake.summary,
        },
    })
}

#[test]
fn matches_the_typescript_watch() -> Result<(), serde_json::Error> {
    let fixture: Fixture = serde_json::from_str(&vanish_recordings::renamed(include_str!(
        "fixtures/watch.json"
    )))?;
    let mut messages = Vec::new();
    for (s, sequence) in fixture.sequences.into_iter().enumerate() {
        let mut watch = sequence.initial;
        for (i, step) in sequence.steps.into_iter().enumerate() {
            let detail = &step.detail;
            let reading = WatchReading {
                head_sha: detail.head_sha.as_deref(),
                checks: &detail.checks,
                mergeability: detail.mergeability,
                viewer: detail.viewer.as_deref(),
                author: Some(&detail.author.login),
                merge_queue_removal: detail.merge_queue_removal.as_ref(),
            };
            let report = evaluate(&watch, &reading, step.remarks.as_deref(), step.now);
            let kinds: Vec<&str> = report.changes.iter().map(Change::kind).collect();
            assert_eq!(kinds, step.kinds, "sequence {s} step {i}");
            assert_eq!(report.exhausted, step.exhausted, "sequence {s} step {i}");
            // The fixture leaves out what TypeScript leaves undefined; both read as the default.
            assert_eq!(report.next, step.next, "sequence {s} step {i}");
            if let Some(expected) = step.message {
                let wake = message(
                    1,
                    "https://github.com/o/r/pull/1",
                    "main",
                    report.next.head_sha.as_deref(),
                    &report,
                );
                assert_eq!(wire(&wake), expected, "sequence {s} step {i}");
                messages.push(wake);
            }
            watch = report.next;
        }
    }
    let ends = [
        end_message(3, "u", true, "main", Some("octo"), Some("0123456789ab")),
        end_message(3, "u", false, "main", None, None),
    ];
    for (wake, expected) in ends.iter().zip(&fixture.ends) {
        assert_eq!(&wire(wake), expected);
    }
    let [first, second, ..] = messages.as_slice() else {
        unreachable!("the fixture wakes more than once");
    };
    let combined = combine(vec![first.clone(), second.clone(), ends[0].clone()]);
    assert_eq!(combined.as_ref().map(wire), Some(fixture.combined));
    Ok(())
}
