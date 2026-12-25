//! Compares this crate with the recorded answers (`expected.json`) for the same input
//! (`cases.json`).
#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::Path;

use serde_json::{Value, json};

use crate::antigravity::{self, OwnMcpTools};
use crate::attachments::{Attachment, AttachmentKind, prompt_blocks};
use crate::elicitation::{Answers, Form};
use crate::files::read_text_file;
use crate::login::{accepted_response, link_state};
use crate::policy::{Disposition, RuntimeMode, RuntimePolicy};
use crate::text::display_text;
use crate::tool::{Progress, ToolState, output_text};

struct Fixtures {
    cases: Value,
    expected: Value,
}

fn fixtures() -> Fixtures {
    let read = |text: &str| serde_json::from_str(text).unwrap();
    Fixtures {
        cases: read(include_str!("../tests/fixtures/cases.json")),
        expected: read(include_str!("../tests/fixtures/expected.json")),
    }
}

fn list(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

/// Pairs each case with its expected answer.
fn pairs<'a>(fixtures: &'a Fixtures, key: &str) -> Vec<(&'a Value, &'a Value)> {
    let (cases, expected) = (list(&fixtures.cases[key]), list(&fixtures.expected[key]));
    assert_eq!(cases.len(), expected.len(), "{key}");
    cases.iter().zip(expected).collect()
}

fn answers(value: &Value) -> Answers {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn question_forms() {
    let fixtures = fixtures();
    for (case, expected) in pairs(&fixtures, "forms") {
        let name = &case["name"];
        let form = Form::parse_antigravity(&case["schema"], case["message"].as_str().unwrap());
        let Some(form) = form else {
            assert!(expected.is_null(), "{name}");
            continue;
        };
        assert_eq!(json!(form.questions), expected["questions"], "{name}");
        let responses: Vec<Value> = list(&case["answers"])
            .iter()
            .map(|given| form.respond(&answers(given)))
            .collect();
        assert_eq!(json!(responses), expected["responses"], "{name}");
    }
}

#[test]
fn permission_requests() {
    let fixtures = fixtures();
    for (case, expected) in pairs(&fixtures, "permissions") {
        let name = &case["name"];
        let request = &case["request"];
        assert_eq!(
            json!(antigravity::question(request)),
            expected["question"],
            "{name}"
        );
        let selected: Vec<Option<String>> = list(&case["answers"])
            .iter()
            .map(|answer| {
                antigravity::question(request)
                    .and_then(|_| antigravity::answered_option(request, answer))
            })
            .collect();
        assert_eq!(json!(selected), expected["selected"], "{name}");
        let options = if antigravity::is_question(&request["toolCall"]) {
            Vec::new()
        } else {
            antigravity::approval_options(request)
        };
        assert_eq!(json!(options), expected["approvalOptions"], "{name}");
    }
}

#[test]
fn permission_dispositions() {
    let fixtures = fixtures();
    let folder = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(folder.path()).unwrap();
    let tool = fixtures.expected["tool"].as_str().unwrap();
    let own = OwnMcpTools {
        server: "vanish".into(),
        tools: [tool.to_owned()].into(),
    };
    let calls = fixtures.cases["toolCalls"]
        .to_string()
        .replace("{root}", &root.to_string_lossy().replace('\\', "/"))
        .replace("{tool}", tool);
    let calls: Value = serde_json::from_str(&calls).unwrap();
    let policies = list(&fixtures.cases["policies"]);
    let dispositions = list(&fixtures.expected["dispositions"]);
    assert_eq!(policies.len(), dispositions.len());
    // The others also set a policy of approval or a sandbox, which the app does not.
    let set = |case: &Value| case.as_object().is_some_and(|fields| fields.len() > 1);
    let cases = policies.iter().zip(dispositions);
    for (case, expected) in cases.filter(|(case, _)| !set(case)) {
        let mut policy: RuntimePolicy = serde_json::from_value(case.clone()).unwrap();
        policy.cwd = Some(root.clone());
        let decided: Vec<Disposition> = list(&calls)
            .iter()
            .map(|call| {
                let mut state = ToolState::default();
                state.apply(call);
                let base = policy.disposition(state.kind(), &state.changed);
                let fields = Value::Object(state.fields.clone());
                antigravity::permission_disposition(&policy, base, &fields, Some(&own))
            })
            .collect();
        assert_eq!(json!(decided), *expected, "{case}");
    }
}

#[test]
fn session_modes_and_meta() {
    let fixtures = fixtures();
    let modes = [
        RuntimeMode::ApprovalRequired,
        RuntimeMode::AutoAcceptEdits,
        RuntimeMode::Auto,
        RuntimeMode::FullAccess,
    ];
    for (mode, old_name) in modes.into_iter().zip(list(&fixtures.expected["modes"])) {
        let names = antigravity::session_modes(mode);
        assert!(names.contains(&old_name.as_str().unwrap()), "{mode:?}");
    }
    for (case, expected) in pairs(&fixtures, "sessionMeta") {
        let eager: Vec<String> = serde_json::from_value(case["eager"].clone()).unwrap();
        let meta = antigravity::session_meta(&case["initialize"], case["append"].as_str(), &eager);
        assert_eq!(json!(meta), *expected, "{case}");
    }
}

#[test]
fn sign_in_links_and_codes() {
    let fixtures = fixtures();
    let login = &fixtures.cases["login"];
    let expected = &fixtures.expected["login"];
    let links: Vec<bool> = list(&login["links"])
        .iter()
        .map(|link| link_state(link.as_str().unwrap()).is_some())
        .collect();
    assert_eq!(json!(links), expected["links"]);
    let state = link_state(login["link"].as_str().unwrap()).unwrap();
    let responses: Vec<Option<&str>> = list(&login["responses"])
        .iter()
        .map(|response| accepted_response(&state, response.as_str().unwrap()))
        .collect();
    assert_eq!(json!(responses), expected["responses"]);
}

#[test]
fn text_updates() {
    let fixtures = fixtures();
    for (case, expected) in pairs(&fixtures, "updates") {
        let got = json!({"text": display_text(&case["content"])});
        assert_eq!(got, *expected, "{case}");
    }
}

#[test]
fn tool_calls() {
    // The recordings leave out the output text.
    let outputs = [
        Some("after\n"),
        Some("out\nbad"),
        None,
        None,
        None,
        Some("a.txt"),
    ];
    let fixtures = fixtures();
    for ((case, expected), shown) in pairs(&fixtures, "toolRuns").into_iter().zip(outputs) {
        let name = &case["name"];
        let mut state = ToolState::default();
        for update in list(&case["updates"]) {
            state.apply(update);
        }
        let status = state.progress().map(|progress| match progress {
            Progress::Pending => "pending",
            Progress::Running => "inProgress",
            Progress::Completed => "completed",
            Progress::Failed => "failed",
        });
        let got = json!({
            "kind": state.kind(), "status": status, "command": state.command(),
            "exitCode": state.exit_code().filter(|_| state.kind() == Some("execute")),
        });
        assert_eq!(got, *expected, "{name}");
        let output = state.output().and_then(output_text);
        assert_eq!(output.as_deref(), shown, "{name}");
    }
}

fn write_files(folder: &Path, files: &Value, base64: bool) {
    use base64::Engine as _;
    for (name, content) in files.as_object().unwrap() {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let content = content.as_str().unwrap();
        let bytes = if base64 {
            base64::engine::general_purpose::STANDARD
                .decode(content)
                .unwrap()
        } else {
            content.as_bytes().to_vec()
        };
        std::fs::write(path, bytes).unwrap();
    }
}

#[tokio::test]
async fn client_file_reads() {
    let fixtures = fixtures();
    let folder = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(folder.path()).unwrap();
    let workspace = root.join("workspace");
    let files = &fixtures.cases["files"];
    write_files(&workspace, &files["files"], false);
    write_files(&workspace, &files["binary"], true);
    std::fs::write(root.join("outside.txt"), "secret").unwrap();
    let reads = list(&files["reads"]);
    let expected = list(&fixtures.expected["reads"]);
    assert_eq!(reads.len(), expected.len());
    for (read, expected) in reads.iter().zip(expected) {
        let mut params = read.clone();
        let path = read["path"]
            .as_str()
            .unwrap()
            .replace("{root}", &workspace.to_string_lossy());
        params["path"] = path.into();
        let got = match read_text_file(params, workspace.clone(), Vec::new()).await {
            Ok(content) => content,
            Err((_, message)) => {
                json!({"error": message.replace(&*workspace.to_string_lossy(), "{root}")})
            }
        };
        assert_eq!(got, *expected, "{read}");
    }
}

#[tokio::test]
async fn prompt_attachments() {
    let fixtures = fixtures();
    let folder = tempfile::tempdir().unwrap();
    write_files(folder.path(), &fixtures.cases["attachFiles"], true);
    let prefix = url::Url::from_file_path(folder.path()).unwrap().to_string();
    for (case, expected) in pairs(&fixtures, "attachments") {
        let attachments: Vec<Attachment> = list(&case["attachments"])
            .iter()
            .map(|entry| {
                let text = |key: &str| entry[key].as_str().unwrap().to_owned();
                Attachment {
                    kind: if entry["type"] == "image" {
                        AttachmentKind::Image
                    } else {
                        AttachmentKind::File
                    },
                    name: text("name"),
                    mime_type: text("mimeType"),
                    path: folder.path().join(text("name")),
                    pasted_text: entry["source"]["_tag"] == "pasted-text",
                }
            })
            .collect();
        let text = case["text"].as_str().unwrap();
        let got = match prompt_blocks(text, &attachments, &case["capabilities"]).await {
            Ok(blocks) => {
                let blocks = json!(blocks).to_string().replace(&prefix, "{root}");
                json!({"blocks": serde_json::from_str::<Value>(&blocks).unwrap()})
            }
            Err(error) => json!({"error": error.to_string()}),
        };
        assert_eq!(got, *expected, "{}", case["name"]);
    }
}
