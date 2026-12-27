//! The texts models read: the tools keep their recorded names and wording
//! (`fixtures/catalog.json`), every tool a text names exists, and the lists keep their size.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::Value;
use vanish_core::sessions::instructions::{
    DEVICE_TOOL_INSTRUCTIONS_WITH_TOOL_SEARCH, PULL_REQUEST_LINKING_INSTRUCTIONS,
    orchestration_instructions,
};
use vanish_core::sessions::presentation::VANISH_TOOLS;
use vanish_mcp::catalog::{Audience, Catalog, When};
use vanish_mcp::exposure::{Exposure, TOOL_CALL, TOOL_SEARCH, list};

/// The tools whose text says less than it did, for what this server does not have: the store of
/// workflows and the origins only other machines set.
const SHORTER: [(&str, &[&str]); 7] = [
    // Its description says that part.
    ("delegate_task", &["isolation"]),
    ("create_threads", &["threads"]),
    ("vanish_thread_launch", &["delegatedFrom", "workflowRun"]),
    ("vanish_thread_group", &["description"]),
    ("vanish_workflow", &["description", "key", "action"]),
    ("vanish_environment_read", &["description"]),
    // Every tab is a tab of this server.
    ("vanish_preview_list", &["description"]),
];

/// The bounds of a schema in the words `tools.json` keeps to: whole numbers without
/// `exclusive…`, and no pattern, which only asked for text without spaces around it.
fn plain(mut schema: Value) -> Value {
    if let Some(items) = schema.as_array_mut() {
        items.iter_mut().for_each(|item| *item = plain(item.take()));
    }
    if let Some(fields) = schema.as_object_mut() {
        fields
            .values_mut()
            .for_each(|field| *field = plain(field.take()));
        if fields.get("type").is_some_and(Value::is_string) {
            fields.shift_remove("pattern");
            for (exclusive, bound, step) in [
                ("exclusiveMinimum", "minimum", 1),
                ("exclusiveMaximum", "maximum", -1),
            ] {
                if let Some(limit) = fields.shift_remove(exclusive) {
                    fields.insert(bound.to_owned(), (limit.as_i64().unwrap() + step).into());
                }
            }
        }
    }
    schema
}

const EVERYONE: Audience = Audience {
    chat: true,
    background_wait: true,
    subagent: false,
    thread_groups: true,
    workflows: true,
    browser: true,
    devices: true,
};

fn names(catalog: &Catalog) -> BTreeSet<&str> {
    catalog
        .all()
        .iter()
        .map(|tool| tool.name.as_str())
        .collect()
}

#[test]
fn the_wording_is_kept() {
    let catalog = Catalog::load().unwrap();
    let old: Vec<Value> = serde_json::from_str(include_str!("fixtures/catalog.json")).unwrap();
    let devices = |tool: &&vanish_mcp::catalog::Tool| tool.when == Some(When::Devices);
    let new = 7 + catalog.all().iter().filter(devices).count();
    assert_eq!(old.len() + new, catalog.all().len());
    for old in old {
        let name = old["name"].as_str().unwrap();
        let tool = catalog
            .get(name)
            .unwrap_or_else(|| panic!("{name} is gone"));
        let now: Value = serde_json::from_str(tool.wire.get()).unwrap();
        let shorter = SHORTER
            .iter()
            .find(|(tool, _)| *tool == name)
            .map_or(&[][..], |(_, parts)| parts);
        for part in ["title", "description", "annotations"] {
            if !shorter.contains(&part) {
                assert_eq!(old[part], now[part], "{part} of {name}");
            }
        }
        assert_eq!(
            old["inputSchema"]["required"], now["inputSchema"]["required"],
            "{name}"
        );
        let empty = serde_json::Map::new();
        let before = old["inputSchema"]["properties"]
            .as_object()
            .unwrap_or(&empty);
        for (key, was) in before {
            if !shorter.contains(&key.as_str()) {
                assert_eq!(
                    plain(was.clone()),
                    now["inputSchema"]["properties"][key],
                    "{key} of {name}"
                );
            }
        }
        for key in now["inputSchema"]["properties"]
            .as_object()
            .unwrap_or(&empty)
            .keys()
        {
            assert!(before.contains_key(key), "{name} takes {key} now");
        }
    }
}

#[test]
fn every_tool_a_text_names_exists() {
    let catalog = Catalog::load().unwrap();
    let known = names(&catalog);
    assert_eq!(known, VANISH_TOOLS.iter().copied().collect());

    // Words in the form of a tool that belong to the providers' own tools.
    let foreign = ["spawn_agent", "run_in_background"];
    let quoted = Regex::new("`([a-z]+(?:_[a-z]+)+)(_\\*)?[`(]").unwrap();
    let check = |text: &str, only_ours: bool| {
        for found in quoted.captures_iter(text) {
            let name = &found[1];
            if foreign.contains(&name) || (only_ours && !name.starts_with("vanish_")) {
                continue;
            }
            let family = found.get(2).is_some();
            let exists = known
                .iter()
                .any(|tool| *tool == name || (family && tool.starts_with(name)));
            assert!(exists, "no tool {name} in: {text}");
        }
    };
    check(&orchestration_instructions(), false);
    check(DEVICE_TOOL_INSTRUCTIONS_WITH_TOOL_SEARCH, false);
    let review = include_str!("../../../../skills/vanish-review/SKILL.md");
    check(review, false);
    for tool in catalog.all() {
        check(tool.wire.get(), true);
    }
    let pulls = Regex::new("[a-z]+_pull_requests?").unwrap();
    for found in pulls.find_iter(PULL_REQUEST_LINKING_INSTRUCTIONS) {
        if found.as_str() != "_pull_request" {
            assert!(
                known.contains(found.as_str()) || found.as_str() == "pull_request",
                "{found:?}"
            );
        }
    }
}

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|kind| kind == "rs") {
            found.push(path);
        }
    }
}

/// What Claude Code, Codex and Antigravity are told is spread over the core: instructions,
/// notices, handoffs, answers. None of it may name a tool that is not there.
#[test]
fn the_core_tells_agents_only_of_tools_that_exist() {
    let catalog = Catalog::load().unwrap();
    let known = names(&catalog);
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vanish-core/src");
    let mut files = Vec::new();
    sources(&core, &mut files);
    // It takes the names of dropped tools out of recordings.
    files.retain(|file| !file.ends_with("testing.rs"));
    // By what the names begin with, which no crate or function shares.
    let tool = Regex::new(
        r"\bvanish_(?:thread|project|worktree|environment|mcp|attachment|workflow|background|pending|submit|theme)_[a-z_]*(\*)?",
    )
    .unwrap();
    let mut seen = 0;
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        let shown = file.display();
        for found in tool.captures_iter(&text) {
            let name = found[0].trim_end_matches('*');
            let family = found.get(1).is_some();
            let exists = known
                .iter()
                .any(|tool| *tool == name || (family && tool.starts_with(name)));
            assert!(exists, "no tool {name} in {shown}");
            seen += 1;
        }
    }
    assert!(seen > 60, "only {seen} names were found");
}

#[test]
fn every_tool_does_something() {
    let arms = include_str!("../src/tools/mod.rs");
    for tool in Catalog::load().unwrap().all() {
        let own = [TOOL_SEARCH, TOOL_CALL].contains(&tool.name.as_str());
        assert!(
            own || matches!(tool.when, Some(When::Browser | When::Devices))
                || tool.name == "html_preview"
                || arms.contains(&format!("\"{}\" =>", tool.name)),
            "{}",
            tool.name
        );
    }
}

/// The user starts a review by other models. A helper that reviews must not start one of its own.
#[test]
fn a_helper_is_not_offered_a_review() {
    let catalog = Catalog::load().unwrap();
    let offered = |subagent| {
        let audience = Audience {
            subagent,
            ..EVERYONE
        };
        list(&catalog, Exposure::All, audience)
            .iter()
            .any(|tool| tool.get().contains("\"vanish_review\""))
    };
    assert_eq!((offered(false), offered(true)), (true, false));
}

/// A list costs tokens in every chat. Before a text grows past these, think about its worth.
#[test]
fn the_lists_stay_small() {
    let catalog = Catalog::load().unwrap();
    let bytes = |exposure| -> usize {
        list(&catalog, exposure, EVERYONE)
            .iter()
            .map(|tool| tool.get().len())
            .sum()
    };
    let (all, direct, proxy) = (
        bytes(Exposure::All),
        bytes(Exposure::Direct),
        bytes(Exposure::Proxy),
    );
    println!("all {all}, direct {direct}, proxy {proxy}");
    // 2 KB of it are `environmentId`, which 38 tools have, and 5.4 KB the devices.
    assert!(all < 67_600, "{all}");
    assert!(direct < 2_800, "{direct}");
    assert!(proxy < 4_050, "{proxy}");
}
