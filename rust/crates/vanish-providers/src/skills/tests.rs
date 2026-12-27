//! The skills of the folders in `skills-cases.json`, compared with those recorded in
//! `skills.jsonl`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{antigravity, claude};
use crate::recorded_checks::{environment, tests_folder};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(tests_folder().join("fixtures").join(name)).unwrap()
}

fn slashes(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn write_all(root: &Path, files: &Value) {
    for (name, contents) in files.as_object().unwrap() {
        let path = root.join(name);
        let Some(contents) = contents.as_str() else {
            std::fs::create_dir_all(path).unwrap();
            continue;
        };
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, contents)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

fn skills(case: &Value, root: &Path) -> Value {
    let filled = case.to_string().replace("$ROOT", &slashes(root));
    let case: Value = serde_json::from_str(&filled).unwrap();
    write_all(root, &case["files"]);
    let cwd = case["cwd"].as_str().map(|cwd| root.join(cwd));
    for folder in cwd.iter().chain([&root.join("home")]) {
        std::fs::create_dir_all(folder).unwrap();
    }
    let found = if case["driver"] == "claude" {
        let mut env = environment(&root.join("home"));
        for (name, value) in case["env"].as_object().into_iter().flatten() {
            env.insert(name.clone(), value.as_str().unwrap().to_owned());
        }
        let sources = claude::Sources {
            folder: case["homePath"].as_str().map(PathBuf::from),
            launch_args: case["launchArgs"].as_str().unwrap_or_default().to_owned(),
            env,
        };
        sources.skills(cwd.as_deref())
    } else {
        let sources = antigravity::Sources {
            home: root.join("home"),
            profile: root.join("profile"),
            expands_home: true,
        };
        sources.skills(&cwd.unwrap()).unwrap()
    };
    let text = json!(found).to_string().replace(r"\\", "/");
    serde_json::from_str(&text.replace(&slashes(root), "$ROOT")).unwrap()
}

#[test]
fn skills_are_the_recorded_ones() {
    let cases: Vec<Value> = serde_json::from_str(&fixture("skills-cases.json")).unwrap();
    let recorded = fixture("skills.jsonl");
    let recorded: Vec<Value> = recorded
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(cases.len(), recorded.len());
    let mut wrong = Vec::new();
    for (case, recorded) in cases.iter().zip(recorded) {
        if case["windowsOnly"] == true && !cfg!(windows) {
            continue;
        }
        let folder = tempfile::tempdir().unwrap();
        let root = vanish_settings::files::dunce_canonicalize(folder.path()).unwrap();
        let found = skills(case, &root);
        let (found, expected) = (
            found.as_array().unwrap(),
            recorded["output"].as_array().unwrap(),
        );
        let label = format!("{} {}", case["driver"], case["name"]);
        for skill in expected.iter().filter(|skill| !found.contains(skill)) {
            wrong.push(format!("{label} misses {skill}"));
        }
        for skill in found.iter().filter(|skill| !expected.contains(skill)) {
            wrong.push(format!("{label} has {skill}"));
        }
        if found != expected && found.len() == expected.len() {
            wrong.push(format!("{label}: maybe the order"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The original has no `~/.agents/skills`, the folder for the skills of every agent, and no
/// `~/.gemini/skills`. `agy` reads both, and in the first any other skill of the name wins.
#[test]
fn antigravity_finds_the_skills_for_every_agent() {
    let folder = tempfile::tempdir().unwrap();
    let root = vanish_settings::files::dunce_canonicalize(folder.path()).unwrap();
    let skill = |name: &str| format!("---\nname: {name}\n---\nDo it.\n");
    let case = json!({ "driver": "antigravity", "cwd": "work", "files": {
        "home/.agents/skills/a/SKILL.md": skill("alpha"),
        "home/.agents/skills/b/SKILL.md": skill("beta"),
        "home/.agents/skills/p/SKILL.md": skill("plugged"),
        "home/.gemini/config/skills/a/SKILL.md": skill("alpha"),
        "home/.gemini/skills/c/SKILL.md": skill("gamma"),
        "profile/config/plugins/p/plugin.json": "{}",
        "profile/config/plugins/p/skills/p/SKILL.md": skill("plugged"),
        "profile/antigravity-acp/builtin/skills/b/SKILL.md": skill("beta"),
    }});
    let found = skills(&case, &root);
    let paths: Vec<_> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|skill| &skill["path"])
        .collect();
    assert_eq!(
        paths,
        [
            "$ROOT/home/.gemini/config/skills/a/SKILL.md",
            "$ROOT/home/.agents/skills/b/SKILL.md",
            "$ROOT/home/.gemini/skills/c/SKILL.md",
            "$ROOT/profile/config/plugins/p/skills/p/SKILL.md",
        ]
    );
}
