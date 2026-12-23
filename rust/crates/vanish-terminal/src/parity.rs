//! The same input through this crate and through the TypeScript code; see
//! `tests/fixtures/record.mjs`.

use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::history::{History, load, neutralize_inherited};
use crate::sanitize::{self, GROUND, Pending, State};

fn fixture<T: for<'de> Deserialize<'de>>(name: &str) -> Vec<T> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{name}.json"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Long values are recorded by their length and ends.
fn brief(value: &str) -> Value {
    let units: Vec<u16> = value.encode_utf16().collect();
    if units.len() <= 200 {
        return value.into();
    }
    json!({
        "units": units.len(),
        "head": String::from_utf16_lossy(&units[..20]),
        "tail": String::from_utf16_lossy(&units[units.len() - 20..]),
    })
}

#[derive(Deserialize)]
struct SanitizerCase {
    chunks: Vec<Value>,
    steps: Vec<[Value; 3]>,
}

#[test]
fn sanitizes_chunk_for_chunk_like_the_original() {
    let cases: Vec<SanitizerCase> = fixture("sanitizer");
    assert!(cases.len() > 2000);
    for (number, case) in cases.iter().enumerate() {
        let mut pending = Pending::default();
        for (step, (chunk, expected)) in case.chunks.iter().zip(&case.steps).enumerate() {
            let data = match chunk.as_str() {
                Some(data) => data.to_owned(),
                None => chunk["repeat"]
                    .as_str()
                    .unwrap()
                    .repeat(chunk["times"].as_u64().unwrap() as usize),
            };
            let mut omitted = String::new();
            let visible =
                sanitize::sanitize(&mut pending, &data, Some(&mut omitted)).into_owned();
            let actual = [brief(&visible), brief(pending.held()), brief(&omitted)];
            assert_eq!(
                &actual, expected,
                "case {number} step {step}: {:?}",
                case.chunks
            );
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetainCase {
    history: String,
    max_bytes: usize,
    kept: String,
    state: Option<State>,
    after: State,
}

#[test]
fn bounds_a_snapshot_like_the_original() {
    for case in fixture::<RetainCase>("retain") {
        let (kept, state) = sanitize::retain_snapshot_history(&case.history, case.max_bytes);
        let context = format!("{:?} at {}", case.history, case.max_bytes);
        assert_eq!(kept, case.kept, "{context}");
        assert_eq!(state, case.state, "{context}");
        assert_eq!(
            sanitize::state_after(GROUND, &case.history),
            case.after,
            "{context}"
        );
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoundedCase {
    max_lines: usize,
    max_bytes: usize,
    steps: Vec<BoundedStep>,
}

#[derive(Deserialize)]
struct BoundedStep {
    append: Option<String>,
    value: String,
}

#[test]
fn trims_history_like_the_original() {
    for (number, case) in fixture::<BoundedCase>("bounded").iter().enumerate() {
        let mut history = History::new(case.max_lines, case.max_bytes, "");
        for (at, step) in case.steps.iter().enumerate() {
            match &step.append {
                Some(data) => history.append(data),
                None => history.clear(),
            }
            assert_eq!(history.value(), step.value, "case {number} step {at}");
        }
    }
}

#[derive(Deserialize)]
struct RestoredCase {
    history: String,
    restored: String,
}

#[test]
fn restores_a_saved_history_like_the_original() {
    let directory = tempfile::tempdir().unwrap();
    for (number, case) in fixture::<RestoredCase>("restored").iter().enumerate() {
        let path = directory.path().join(format!("{number}.log"));
        std::fs::write(&path, &case.history).unwrap();
        let loaded = load(&path, 20, 400).unwrap().value();
        let neutral = neutralize_inherited(&loaded, 20, 400);
        let restored = History::new(20, 400, &neutral).value();
        assert_eq!(restored, case.restored, "{:?}", case.history);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnfinishedCase {
    output: String,
    history: String,
    stated_history: String,
    state: Option<State>,
    replay: Option<String>,
}

#[test]
fn snapshots_and_clears_an_unfinished_sequence_like_the_original() {
    for case in fixture::<UnfinishedCase>("unfinished") {
        let mut pending = Pending::default();
        let visible = sanitize::sanitize(&mut pending, &case.output, None);
        let history = History::new(20, 400, &visible).value();
        let context = format!("{:?}", case.output);
        assert_eq!(
            pending.snapshot(history.clone(), false),
            (case.history, None),
            "{context}"
        );
        assert_eq!(
            pending.snapshot(history, true),
            (case.stated_history, case.state),
            "{context}"
        );
        pending.drop_executed_controls();
        assert_eq!(
            pending.replay(),
            case.replay.unwrap_or_default(),
            "{context}"
        );
    }
}
