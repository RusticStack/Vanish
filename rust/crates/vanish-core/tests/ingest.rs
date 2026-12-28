//! Replays the recorded provider updates (`ingest.jsonl.gz`) through `Sessions::ingest`.
//! `INGEST=turn.terminal` checks only those updates.

use std::sync::Arc;

use serde_json::Value;
use vanish_core::Env;
use vanish_core::model::IngestInput;
use vanish_core::sessions::Sessions;
use vanish_core::store::Store;
use vanish_core::streams::Live;
use vanish_core::testing::{
    FixedClock, FixedSettings, Fixture, RecordedIds, compare, decode, folder, on_all_cores, time,
};
use vanish_db::Database;

type Failed = Box<dyn std::error::Error + Send + Sync>;
type Outcome = Result<(), Failed>;

#[test]
fn recorded_updates_are_stored_as_today() -> Outcome {
    let fixture = Fixture::load("ingest")?;
    let dir = folder()?;
    let only = std::env::var("INGEST").ok();
    let kind = |case: &Value| {
        case["input"]["event"]["type"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let cases = fixture.cases.iter().enumerate();
    let cases: Vec<_> = cases
        .filter(|(_, case)| only.as_ref().is_none_or(|only| *only == kind(case)))
        // The recorded call was cut off by the test's own teardown: there is no output of it.
        .filter(|(_, case)| case["out"]["error"]["tag"] != "Interrupted")
        .collect();
    let replay = async |&(index, case): &(usize, &Value)| -> Result<Option<String>, Failed> {
        let input: IngestInput = decode(&case["input"], "input")?;
        let records = fixture.state(&case["state"])?;
        let database = Database::open(dir.join(format!("{index}.sqlite")))?;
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
        Ok(difference)
    };
    let mut failures = Vec::new();
    for ((index, case), replayed) in cases.iter().zip(on_all_cores(&cases, replay)?) {
        if let Some(difference) = replayed? {
            let (kind, test) = (kind(case), case["test"].as_str().unwrap_or_default());
            failures.push(format!("case {index} ({kind}, {test}):\n{difference}"));
        }
    }
    let checked = cases.len();
    assert!(checked > 0, "no case of {only:?}");
    assert!(
        failures.is_empty(),
        "{} of {checked} differ\n{}",
        failures.len(),
        failures[..failures.len().min(10)].join("\n")
    );
    Ok(())
}
