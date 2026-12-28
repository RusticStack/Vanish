//! The Git host used by headless tests and pictures.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::{SampleBranch, field, note, same, sample};

#[derive(Default)]
pub(super) struct SampleHomes {
    mode: String,
    choices: HashMap<String, (Option<String>, Option<String>)>,
    downloaded: HashSet<String>,
}

impl SampleHomes {
    pub(super) fn new(mode: String) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }
}

pub(super) fn answer(method: &str, input: &Value) -> Result<Value, String> {
    let cwd = field(input, "cwd");
    if method != "git.readHomes" {
        note(method.trim_start_matches("git."), input);
    }
    sample(|all| {
        let repo = all
            .repositories
            .iter_mut()
            .find(|r| same(&r.folder, cwd))
            .ok_or("There is no checkout here.")?;
        let sample = &mut all.homes;
        let mode = sample.mode.as_str();
        let plain = matches!(mode, "" | "plain");
        let configured = !plain && mode != "unconfigured";
        let (chosen, mirror) = sample.choices.entry(cwd.to_owned()).or_insert_with(|| {
            (
                configured.then(|| "gitea".to_owned()),
                configured.then(|| "origin".to_owned()),
            )
        });
        let origin = (!plain || repo.origin).then_some("origin");
        let primary = chosen.as_deref().or(origin);
        match method {
            "git.readHomes" => {
                let mut remotes = Vec::new();
                if origin.is_some() {
                    remotes.push(json!({"name":"origin", "host":"github.com"}));
                }
                if !plain {
                    remotes.push(json!({"name":"gitea", "host":"git.harbor.test:3000"}));
                }
                let missing = !sample.downloaded.contains(cwd);
                let large = (!plain).then(|| {
                    json!({
                        "installed": true,
                        "missingFiles": if missing {2} else {0},
                        "missingBytes": if missing {13_107_200} else {0},
                        "download": {
                            "address":"https://assets.harbor.test/harbor-api/info/lfs",
                            "confirmation":"download-assets",
                        },
                        "upload": { "address": "https://git.harbor.test:3000/harbor-api/info/lfs" },
                    })
                });
                Ok(json!({
                    "remotes":remotes, "primary":primary, "chosenPrimary":chosen, "mirror":mirror,
                    "gitPushRemote":origin, "largeFiles":large,
                }))
            }
            "git.setHomes" => {
                *chosen = input["primary"].as_str().map(String::from);
                *mirror = input["mirror"].as_str().map(String::from);
                Ok(Value::Null)
            }
            "git.compareMirror" => {
                let state = match mode {
                    "unavailable" => return Err("The mirror did not respond.".into()),
                    "behind" | "catching-up" => "behind",
                    "own" | "unknown" => mode,
                    _ => "in-sync",
                };
                let branches = if state == "in-sync" {
                    vec![]
                } else {
                    vec![json!({
                        "name": if state == "behind" { "main" } else { "feature/billing" },
                        "state":state, "primaryOid":"b".repeat(40), "mirrorOid":"a".repeat(40),
                    })]
                };
                Ok(json!({
                    "primary":primary, "mirror":mirror, "state":state, "branches":branches,
                    "reason": (state == "unknown").then_some("Local history is incomplete."),
                    "lastError": (state == "own").then_some("The mirror rejected the last update."),
                    "graceMs": if mode == "catching-up" { 30_000 } else { 0 },
                }))
            }
            "git.rescueMirror" => {
                let name = field(input, "local");
                if field(input, "oid") != "a".repeat(40)
                    || repo.branches.iter().any(|branch| branch.name == name)
                {
                    return Err("Choose a new branch name and check the mirror commit.".into());
                }
                repo.branches.push(SampleBranch {
                    name: name.into(),
                    remote: false,
                    worktree: None,
                });
                Ok(Value::Null)
            }
            "git.downloadLargeFiles" if field(input, "confirmation") == "download-assets" => {
                sample.downloaded.insert(cwd.into());
                Ok(Value::Null)
            }
            _ => Err("Confirm the download address.".into()),
        }
    })
}
