//! Replays the recorded provider updates (`ingest.jsonl.gz`) through `Sessions::ingest`.
//! `INGEST=turn.terminal` checks only those updates.

use std::sync::Arc;

use vanish_core::Env;
use vanish_core::model::IngestInput;
use vanish_core::sessions::Sessions;
use vanish_core::store::Store;
use vanish_core::streams::Live;
use vanish_core::testing::{
    FixedClock, FixedSettings, Fixture, RecordedIds, compare, decode, time,
};
use vanish_db::Database;

type Outcome = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn recorded_updates_are_stored_as_today() -> Outcome {
    let fixture = Fixture::load("ingest")?;
    let dir = tempfile::tempdir()?;
    let only = std::env::var("INGEST").ok();
    let mut checked = 0;
    let mut failures = Vec::new();
    for (index, case) in fixture.cases.iter().enumerate() {
        let kind = case["input"]["event"]["type"].as_str().unwrap_or_default();
        if only.as_deref().is_some_and(|only| only != kind) {
            continue;
        }
        // The recorded call was cut off by the test's own teardown: there is no output of it.
        if case["out"]["error"]["tag"] == "Interrupted" {
            continue;
        }
        checked += 1;
        let input: IngestInput = decode(&case["input"], "input")?;
        let records = fixture.state(&case["state"])?;
        let database = Database::open(dir.path().join(format!("{index}.sqlite")))?;
        let store = Store::open(database).await?;
        store.transact(move |tx| tx.load(&records)).await?;
        let ids = Arc::new(RecordedIds::new(&case["ids"]));
        let env = Env {
            store,
            clock: Arc::new(FixedClock(time(&case["now"])?)),
            ids: Arc::clone(&ids) as _,
            settings: Arc::new(FixedSettings(fixture.settings(case)?)),
        };
        let sessions = Sessions::new(env, Arc::new(Live::default()), Vec::new());
        let difference = match sessions.ingest(input).await {
            Ok(_) if !case["out"]["error"].is_null() => Some("an error was recorded".to_owned()),
            Ok(stored) => compare(&case["out"]["stored"], &stored, &["sequence"])
                .or_else(|| (ids.left() > 0).then(|| format!("{} ids unused", ids.left()))),
            Err(_) if !case["out"]["error"].is_null() => None,
            Err(error) => Some(error.to_string()),
        };
        if let Some(difference) = difference {
            let test = case["test"].as_str().unwrap_or_default();
            failures.push(format!("case {index} ({kind}, {test}):\n{difference}"));
        }
    }
    assert!(checked > 0, "no case of {only:?}");
    assert!(
        failures.is_empty(),
        "{} of {checked} differ\n{}",
        failures.len(),
        failures[..failures.len().min(10)].join("\n")
    );
    Ok(())
}
