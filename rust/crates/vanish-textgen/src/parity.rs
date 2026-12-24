//! Compares prompts and text rules with `tests/fixtures/texts.json.gz`, recorded from the
//! TypeScript server by `tests/record/texts.mjs`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::io::Read as _;

use serde_json::Value;
use vanish_contracts::BranchNamingMode;
use vanish_git::branch_name::{Naming, branch_name_from_title, generated_branch_name};

use crate::codex::{EXEC, MCP_LIST};
use crate::prompt::{self, ForkSource, TitleSubject};
use crate::{Attachment, Changes, reply};

fn recorded() -> Value {
    let packed = include_bytes!("../tests/fixtures/texts.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(&packed[..])
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn attachments(input: &Value) -> Vec<Attachment> {
    let all = input["attachments"].as_array().into_iter().flatten();
    all.map(|a| Attachment::new(&serde_json::from_value(a.clone()).unwrap(), None))
        .collect()
}

fn asked(kind: &str, input: &Value) -> String {
    let text = |key: &str| input[key].as_str();
    let files = attachments(input);
    match kind {
        "commit" => prompt::commit(
            &Changes {
                branch: text("branch"),
                staged_summary: text("stagedSummary").unwrap(),
                staged_patch: text("stagedPatch").unwrap(),
                with_branch: input["includeBranch"] == true,
            },
            input["policy"]["commitInstructions"]
                .as_str()
                .unwrap_or_default(),
        ),
        "branch" => prompt::branch(
            text("message").unwrap(),
            &files,
            input["naming"]["mode"].as_str().unwrap().parse().unwrap(),
            input["naming"]["instructions"].as_str().unwrap(),
        ),
        "title" => prompt::title(
            &TitleSubject {
                project_title: text("projectTitle"),
                message: text("message").unwrap(),
                attachments: &files,
                previous_title: text("previousTitle"),
                fork_source: input.get("forkSource").map(|source| ForkSource {
                    title: source["title"].as_str().unwrap(),
                    history: source["history"].as_str().unwrap(),
                }),
            },
            text("linkedContext"),
            text("instructions").unwrap_or_default(),
        ),
        other => panic!("{other}"),
    }
}

/// Where two texts part, for a readable failure.
fn difference(ours: &str, theirs: &str) -> Option<String> {
    let at = ours
        .char_indices()
        .zip(theirs.chars())
        .find(|((_, a), b)| a != b)
        .map_or(ours.len().min(theirs.len()), |((at, _), _)| at);
    (ours != theirs).then(|| {
        let around = |text: &str| -> String { text[at..].chars().take(80).collect() };
        format!("at {at}: {:?} / {:?}", around(ours), around(theirs))
    })
}

#[test]
fn prompts_are_unchanged() {
    let recorded = recorded();
    let prompts = recorded["prompts"].as_array().unwrap();
    assert_eq!(prompts.len(), 39);
    for (index, case) in prompts.iter().enumerate() {
        let kind = case["kind"].as_str().unwrap();
        let ours = asked(kind, &case["input"]);
        if let Some(difference) = difference(&ours, case["prompt"].as_str().unwrap()) {
            panic!("{kind} {index} differs {difference}");
        }
    }
    for (ours, name) in [
        (crate::COMMIT_SCHEMA, "commit"),
        (crate::COMMIT_AND_BRANCH_SCHEMA, "commitWithBranch"),
        (crate::BRANCH_SCHEMA, "branch"),
        (crate::TITLE_SCHEMA, "title"),
    ] {
        assert_eq!(recorded["schemas"][name], ours);
    }
}

fn compare(group: &str, ours: impl Fn(&Value) -> Value) {
    let recorded = recorded();
    let cases = recorded[group].as_array().unwrap();
    assert!(!cases.is_empty());
    let wrong: Vec<String> = cases
        .iter()
        .map(|case| (case, ours(case)))
        .filter(|(case, ours)| case["output"] != *ours)
        .map(|(case, ours)| format!("{case} is {ours}"))
        .collect();
    assert!(wrong.is_empty(), "{group}: {wrong:#?}");
}

fn input(case: &Value) -> &str {
    case["input"].as_str().unwrap()
}

#[test]
fn answers_are_cleaned_up_as_before() {
    compare("subjects", |case| reply::commit_subject(input(case)).into());
    compare("titles", |case| reply::thread_title(input(case)).into());
    compare("objects", |case| reply::json_object(input(case)).into());
}

#[test]
fn branches_are_named_as_before() {
    compare("branches", |case| {
        let naming = match case["mode"].as_str().unwrap().parse().unwrap() {
            BranchNamingMode::Static => Naming::Static {
                prefix: case["prefix"].as_str().unwrap(),
            },
            BranchNamingMode::Semantic => Naming::Semantic,
            BranchNamingMode::Custom => Naming::Custom,
        };
        generated_branch_name(case["raw"].as_str().unwrap(), naming).into()
    });
    compare("branchesFromTitles", |case| {
        branch_name_from_title(input(case)).into()
    });
}

#[test]
fn codex_gets_the_launch_arguments_it_understands() {
    let recorded = recorded();
    for case in recorded["launchArgs"].as_array().unwrap() {
        let mut launch = vanish_codex::Launch::new(".");
        launch.launch_args = input(case).to_owned();
        let own = launch.user_arguments();
        assert_eq!(case["exec"], Value::from(EXEC.keep(&own)), "{case}");
        assert_eq!(case["mcpList"], Value::from(MCP_LIST.keep(&own)), "{case}");
    }
}
