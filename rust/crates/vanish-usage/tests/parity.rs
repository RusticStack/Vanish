//! The same transcripts, settings and requests as `fixtures/generate.ts` gave the TypeScript
//! server, compared with what that server answered.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use serde_json::{Value, json};
use support::{Home, differences, fixture, input};
use vanish_usage::CodexTurn;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn apply(home: &Home, step: &Value) {
    for (relative, content) in step["write"].as_object().unwrap() {
        if let Some(text) = content.as_str() {
            home.write(relative, text.as_bytes());
        } else if let Some(text) = content["zstd"].as_str() {
            let compressed = ruzstd::encoding::compress_to_vec(
                text.as_bytes(),
                ruzstd::encoding::CompressionLevel::Fastest,
            );
            home.write(relative, &compressed);
        } else {
            home.write(relative, b"");
            let db = vanish_db::rusqlite::Connection::open(home.path.join(relative)).unwrap();
            db.execute_batch(
                "CREATE TABLE gen_metadata (idx INTEGER, data BLOB);
                 CREATE TABLE steps (idx INTEGER, metadata BLOB)",
            )
            .unwrap();
            for row in content["sqlite"].as_array().unwrap() {
                db.execute(
                    &format!("INSERT INTO {} VALUES (?1, ?2)", row[0].as_str().unwrap()),
                    (row[1].as_i64().unwrap(), unhex(row[2].as_str().unwrap())),
                )
                .unwrap();
            }
        }
    }
    for relative in step["remove"].as_array().into_iter().flatten() {
        std::fs::remove_file(home.path.join(relative.as_str().unwrap())).unwrap();
    }
}

fn portable(value: Value, home: &Home) -> Value {
    match value {
        Value::String(text) => {
            let slashed = text.replace('\\', "/");
            // Account folders are named as `vanish-acp` names them, not as the old server did.
            let profile = "antigravity/616e746967726176697479";
            if slashed.contains(&home.text()) {
                Value::String(
                    slashed
                        .replace(&home.text(), "$HOME")
                        .replace(profile, "antigravity/<antigravity>"),
                )
            } else {
                Value::String(text)
            }
        }
        Value::Array(items) => items.into_iter().map(|v| portable(v, home)).collect(),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, v)| (key, portable(v, home)))
                .collect(),
        ),
        other => other,
    }
}

#[tokio::test]
async fn answers_as_the_typescript_server_did() {
    let cases = fixture("cases.json");
    let expected = fixture("expected.json");
    let home = Home::new();
    let turns: Vec<CodexTurn> = cases["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|turn| CodexTurn {
            native_turn_id: turn["nativeTurnId"].as_str().unwrap().to_owned(),
            native_thread_id: turn["nativeThreadId"].as_str().map(str::to_owned),
            selection: serde_json::from_value(turn["selection"].clone()).unwrap(),
        })
        .collect();
    let settings = home.settings(&cases["settings"]);
    let usage = home.usage(settings.clone(), turns.clone(), &cases["rates"]);

    let mut answers = expected.as_array().unwrap().iter();
    let mut wrong = Vec::new();
    for (number, step) in cases["steps"].as_array().unwrap().iter().enumerate() {
        apply(&home, step);
        for (read, request) in step["reads"].as_array().unwrap().iter().enumerate() {
            let summary = usage.summary(input(request)).await.unwrap();
            let summary = serde_json::to_value(summary).unwrap();
            let sources: Vec<Value> = summary["sources"]
                .as_array()
                .unwrap()
                .iter()
                .map(|source| {
                    let mut source = source.clone();
                    let print = &source["fingerprint"];
                    source["fingerprint"] = json!({
                        "provider": print["provider"],
                        "resolvedHomePath": print["resolvedHomePath"],
                    });
                    source
                })
                .collect();
            let mut actual = json!({
                "buckets": summary["buckets"],
                "sources": sources,
                "accessRequests": summary["accessRequests"],
            });
            if let Some(filter) = summary.get("modelFilter") {
                actual["modelFilter"] = filter.clone();
            }
            differences(
                &format!("step {number} read {read}"),
                answers.next().unwrap(),
                &portable(actual, &home),
                &mut wrong,
            );
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // A new process reads the cache the first one saved and answers the same.
    let last = input(&cases["steps"][1]["reads"][0]);
    let before = usage.summary(last.clone()).await.unwrap();
    let restarted = home.usage(settings, turns, &cases["rates"]);
    let after = restarted.summary(last.clone()).await.unwrap();
    assert_eq!(after.buckets, before.buckets);
    assert_eq!(after.sources, before.sources);

    // A matching revision leaves the buckets out.
    let mut known = last;
    known.if_revision = after.revision;
    let unchanged = restarted.summary(known).await.unwrap();
    assert!(unchanged.buckets.is_empty() && unchanged.not_modified.is_some());
}
