//! What the recorded output schemas and results were told, against `output_schema`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::Value;
use vanish_core::output_schema::{is_usable, mismatch};
use vanish_core::testing::Fixture;

/// Schemas whose answer differs on purpose, as the recording holds them, and why.
const ACCEPTED: &[(&str, &str)] = &[
    (
        r##"{"type":"object","properties":{"a":{"type":"string"}},"additionalProperties":{"type":"number"}}"##,
        "taken here: other properties of another type were a limit of the original's library",
    ),
    (
        r##"{"anyOf":[{"type":"object","properties":{"a":{"type":"string"}}},{"type":"object","properties":{"b":{"type":"string"}}}],"allOf":[{"anyOf":[{"type":"object","required":["a"]},{"type":"object","required":["b"]}]}]}"##,
        "taken here: overlapping unions were a limit of the original's library",
    ),
    (
        r##"{"type":"object","required":["a"],"additionalProperties":false}"##,
        "no value fits; here the refusal says which property is the reason",
    ),
    (
        r##"{"type":"object","properties":{"a":{"type":"string"}},"required":["a","b"],"additionalProperties":false}"##,
        "no value fits; here the refusal says which property is the reason",
    ),
    (
        r##"{"allOf":[{"type":"string"},{"type":"number"}]}"##,
        "no value fits; here the refusal names the first type",
    ),
    (
        r##"{"type":"object","anyOf":[{"required":["a"]},{"required":["b"]}],"properties":{"a":{"type":"string"},"b":{"type":"string"}}}"##,
        "one problem was told once for each member of the union",
    ),
    (
        r##"{"type":"object","properties":{"a":{"type":"string"}},"additionalProperties":{"type":"string"}}"##,
        "the problem of a listed property was told twice",
    ),
    (
        r##"{"$ref":"#/$defs/A","$defs":{"A":{"type":"object","properties":{"b":{"$ref":"#/$defs/B"}},"required":[]},"B":{"anyOf":[{"type":"null"},{"$ref":"#/$defs/A"}]}}}"##,
        "a loop was told by the name of the other definition in it",
    ),
];

fn told(schema: &Value, json: &str) -> Option<String> {
    let value = serde_json::from_str(json).unwrap();
    mismatch(schema, &value).map(|cause| format!("The result does not match the schema.\n{cause}"))
}

#[test]
fn recorded_schemas_and_results() {
    let fixture = Fixture::load("output").unwrap();
    let mut differences = Vec::new();
    let mut accepted = std::collections::BTreeSet::new();
    let mut compared = 0;
    for case in &fixture.cases {
        let schema = &case["schema"];
        let mut found = Vec::new();
        if is_usable(schema) != case["problem"].is_null() {
            found.push(format!("usable, recorded: {}", case["problem"]));
        }
        for result in case["results"].as_array().unwrap() {
            compared += 1;
            let ours = told(schema, result["json"].as_str().unwrap());
            if ours.as_deref() != result["rejection"].as_str() {
                found.push(format!(
                    "{}\n  ours:     {ours:?}\n  recorded: {:?}",
                    result["json"],
                    result["rejection"].as_str()
                ));
            }
        }
        if found.is_empty() {
            continue;
        }
        let text = schema.to_string();
        if ACCEPTED.iter().any(|(known, _)| *known == text) {
            accepted.insert(text);
        } else {
            differences.push(format!("{text}\n{}", found.join("\n")));
        }
    }
    println!(
        "{} schemas, {compared} results, {} schemas accepted",
        fixture.cases.len(),
        accepted.len()
    );
    assert!(
        differences.is_empty(),
        "{} differ\n{}",
        differences.len(),
        differences.join("\n\n")
    );
    assert_eq!(
        accepted.len(),
        ACCEPTED.len(),
        "an accepted difference is gone"
    );
}

/// A schema can ask for far more work than its size: it is refused, not worked through.
#[test]
fn a_schema_that_multiplies_its_work_ends() {
    let mut definitions = serde_json::Map::new();
    for level in 0..40 {
        let next = serde_json::json!({ "$ref": format!("#/$defs/L{}", level + 1) });
        definitions.insert(
            format!("L{level}"),
            serde_json::json!({ "anyOf": [next.clone(), next] }),
        );
    }
    definitions.insert("L40".to_owned(), serde_json::json!({ "type": "string" }));
    let schema = serde_json::json!({ "$ref": "#/$defs/L0", "$defs": definitions });
    let started = std::time::Instant::now();
    assert!(told(&schema, "1").is_some());
    assert!(started.elapsed() < std::time::Duration::from_secs(60));
}
