//! The answers of `fixtures/recorded.jsonl` read as the TypeScript server reads them.
//! `fixtures/decoded.json` is what its functions made of the same answers.

mod common;

use common::{Test, gh_program, project};
use serde_json::{Value, json};
use vanish_github::GitHub;
use vanish_github::issue::{IssueListInput, IssueRef, IssueScope, Issues};
use vanish_github::pr::decode;

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// The `data` GitHub answered to `operation`.
fn answer(operation: &str) -> Result<Value, Box<dyn std::error::Error>> {
    let asked = format!("query {operation}(");
    for line in std::fs::read_to_string(fixture("recorded.jsonl"))?.lines() {
        let held: Value = serde_json::from_str(line)?;
        if held["stdin"].as_str().is_some_and(|s| s.contains(&asked)) {
            let out = held["stdout"].as_str().unwrap_or_default();
            let body = out.split_once("\r\n\r\n").map_or("", |(_, body)| body);
            let body: Value = serde_json::from_str(body)?;
            return Ok(body["data"].clone());
        }
    }
    Err(format!("{operation} was not recorded").into())
}

/// Every difference, by path.
fn differences(path: &str, expected: &Value, actual: &Value, out: &mut Vec<String>) {
    match (expected, actual) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: std::collections::BTreeSet<_> = a.keys().chain(b.keys()).collect();
            for key in keys {
                let at = format!("{path}.{key}");
                match (a.get(key), b.get(key)) {
                    (Some(a), Some(b)) => differences(&at, a, b, out),
                    (a, b) => out.push(format!("{at}: expected {a:?}, got {b:?}")),
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (index, (a, b)) in a.iter().zip(b).enumerate() {
                differences(&format!("{path}[{index}]"), a, b, out);
            }
        }
        _ if expected == actual => {}
        _ => out.push(format!("{path}: expected {expected}, got {actual}")),
    }
}

#[track_caller]
fn same(name: &str, expected: &Value, actual: &Value) {
    let mut out = Vec::new();
    differences(name, expected, actual, &mut out);
    out.truncate(30);
    assert!(out.is_empty(), "{out:#?}");
}

#[test]
fn pull_requests_read_like_the_typescript_server() -> Test {
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(fixture("decoded.json"))?)?;
    let rows = answer("PullRequestSearchWithStacks")?;
    let rows: Vec<Value> = rows["search"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(decode::row)
        .map(|(item, repository)| Ok(json!({ "item": item, "repository": repository })))
        .collect::<serde_json::Result<_>>()?;
    // `nodeId` only feeds a later lookup and is on no wire shape.
    let mut wanted_rows = expected["rows"]["rows"].clone();
    for row in wanted_rows.as_array_mut().into_iter().flatten() {
        if let Some(item) = row["item"].as_object_mut() {
            item.remove("nodeId");
        }
    }
    same("rows", &wanted_rows, &Value::Array(rows));

    let repository = answer("PullRequestCore")?["repository"].clone();
    let core = decode::core(&repository).ok_or("no pull request")?;
    let wanted = &expected["core"];
    let item = serde_json::to_value(&core.item)?;
    for (key, value) in item.as_object().into_iter().flatten() {
        same(key, &wanted[key], value);
    }
    same(
        "checks",
        &wanted["checks"],
        &serde_json::to_value(&core.checks)?,
    );
    same("headSha", &wanted["headSha"], &json!(core.head_sha));
    same("body", &wanted["body"], &json!(core.body));
    same(
        "changedFiles",
        &wanted["changedFiles"],
        &json!(core.changed_files),
    );
    same("mergedBy", &wanted["mergedBy"], &json!(core.merged_by));
    same(
        "mergeCapabilities",
        &wanted["viewerAccess"]["mergeCapabilities"],
        &serde_json::to_value(&core.merge_capabilities)?,
    );
    let permissions = decode::permissions(&core.access);
    assert_eq!(
        core.access.can_write,
        wanted["viewerAccess"]["canWrite"] == true
    );
    assert!(permissions.comment);
    Ok(())
}

#[tokio::test]
async fn issues_read_like_the_typescript_server() -> Test {
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(fixture("decoded.json"))?)?;
    let dir = tempfile::tempdir()?;
    std::fs::copy(fixture("recorded.jsonl"), dir.path().join("recorded.jsonl"))?;
    let issues = Issues::new(GitHub::new(gh_program(dir.path(), Vec::new())));
    issues.set_projects(vec![project(dir.path(), "cli/cli")]);

    let listed = issues
        .list(&IssueListInput {
            state: "open".into(),
            limit: Some(10),
            ..IssueListInput::default()
        })
        .await?;
    let listed = serde_json::to_value(&listed)?;
    let items: Vec<Value> = listed["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            let mut entry = entry.clone();
            if let Some(entry) = entry.as_object_mut() {
                for added in ["tracker", "host", "scope", "projectId", "projectTitle"] {
                    entry.remove(added);
                }
            }
            entry
        })
        .collect();
    same(
        "search",
        &expected["issueSearch"]["items"],
        &Value::Array(items),
    );

    let at = IssueScope {
        project_id: "p".into(),
        host: None,
        scope: "cli/cli".into(),
    };
    let detail = issues
        .detail(
            &IssueRef {
                at,
                key: "15423".into(),
            },
            false,
        )
        .await?;
    same(
        "issue",
        &expected["issue"],
        &serde_json::to_value(&detail.issue)?,
    );
    Ok(())
}

#[test]
fn files_are_sorted_like_the_typescript_server() -> Test {
    let expected: std::collections::BTreeMap<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(fixture("kinds.json"))?)?;
    assert!(expected.len() > 50);
    for (path, kind) in expected {
        let found = serde_json::to_value(vanish_github::pr::breakdown::classify(&path))?;
        assert_eq!(found, kind, "{path}");
    }
    Ok(())
}
