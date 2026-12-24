//! Project commands against what `ProjectCommands.ts` answered (`record/projects.mjs`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::Value;
use vanish_contracts::DateTimeUtc;
use vanish_core::decide::project::decide_project;
use vanish_core::model::{ProjectCommand, ProjectRecord};
use vanish_core::testing::{Fixture, RecordedIds, differences};

#[test]
fn project_commands_answer_as_recorded() {
    let fixture = Fixture::load("projects").unwrap();
    let mut failures = Vec::new();
    for case in &fixture.cases {
        let command: ProjectCommand = serde_json::from_value(case["command"].clone()).unwrap();
        let projects: Vec<ProjectRecord> =
            serde_json::from_value(case["projects"].clone()).unwrap();
        let now = DateTimeUtc::parse(case["now"].as_str().unwrap()).unwrap();
        let ids = RecordedIds::new(&serde_json::json!([{ "kind": "event", "id": "event:1" }]));
        let out = match decide_project(&command, &projects, now, &ids) {
            Ok(event) => {
                let mut event = serde_json::to_value(event).unwrap();
                // The store gives the sequence.
                event.as_object_mut().unwrap().remove("sequence");
                serde_json::json!({ "event": event })
            }
            Err(error) => serde_json::json!({
                "error": { "tag": error.tag(), "message": error.to_string() }
            }),
        };
        let found: Vec<String> = differences(&case["out"], &out, &[]).into_iter().collect();
        if !found.is_empty() {
            failures.push(format!(
                "{}\n  {}",
                Value::to_string(&case["command"]),
                found.join("\n  ")
            ));
        }
    }
    assert!(!fixture.cases.is_empty());
    assert!(
        failures.is_empty(),
        "{} of {} differ:\n{}",
        failures.len(),
        fixture.cases.len(),
        failures.join("\n")
    );
    println!("{} project commands match", fixture.cases.len());
}
