//! Checks the accounts of the fake programs in `tests/fake` and compares with what was recorded for
//! them (`tests/fixtures/*-checks.jsonl`).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vanish_contracts::{ProviderInstanceId, ServerProvider};

use crate::claude::ClaudeAccount;
use crate::codex::CodexAccount;
use crate::env::Env;
use crate::instances::{DriverSettings, Instance};
use crate::snapshot;

pub(crate) fn tests_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

pub(crate) fn fake(name: &str) -> String {
    let file = if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_owned()
    };
    tests_folder()
        .join("fake")
        .join("bin")
        .join(file)
        .display()
        .to_string()
}

/// An environment without anything of the person running the tests.
pub(crate) fn environment(home: &Path) -> Env {
    let mut env = Env::new();
    for name in [
        "SystemRoot",
        "ComSpec",
        "PATHEXT",
        "TEMP",
        "TMP",
        "PATH",
        "Path",
    ] {
        if let Ok(value) = std::env::var(name) {
            env.insert(name.to_uppercase(), value);
        }
    }
    for name in ["HOME", "USERPROFILE"] {
        env.insert(name.to_owned(), home.display().to_string());
    }
    env
}

pub(crate) fn instance(driver: &str, config: &Value) -> Instance {
    let config = serde_json::from_value(json!({ "driver": driver, "config": config })).unwrap();
    Instance::read(&ProviderInstanceId::new(driver).unwrap(), &config).unwrap()
}

pub(crate) fn blank(instance: &Instance) -> ServerProvider {
    snapshot::blank(
        &instance.id,
        &instance.config.driver,
        instance.driver.display_name(),
        snapshot::now(),
    )
}

/// Replaces the folder of a run, the time and what the recordings leave out.
fn plain(value: &mut Value, home: &str) {
    match value {
        Value::String(text) => {
            let quoted = Value::from(home).to_string();
            *text = text
                .replace(quoted.trim_matches('"'), "$HOME")
                .replace(home, "$HOME");
            *text = text.replace(r"\\", "/").replace('\\', "/");
        }
        Value::Array(items) => items.iter_mut().for_each(|item| plain(item, home)),
        Value::Object(fields) => {
            fields.retain(|_, value| !value.is_null());
            for (name, value) in fields {
                if name == "checkedAt" {
                    *value = json!("$NOW");
                } else {
                    plain(value, home);
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn scenarios(driver: &str) -> Vec<Value> {
    let path = tests_folder().join(format!("fixtures/{driver}-scenarios.json"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Compares with the recording; what only the registry adds is left out.
pub(crate) fn differences(driver: &str, answers: Vec<(ServerProvider, String)>) -> Vec<String> {
    let recorded =
        std::fs::read_to_string(tests_folder().join(format!("fixtures/{driver}-checks.jsonl")))
            .unwrap();
    let recorded: Vec<Value> = recorded
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(recorded.len(), answers.len());
    let mut wrong = Vec::new();
    for (case, (answer, home)) in recorded.into_iter().zip(answers) {
        let mut expected = case["output"].clone();
        let mut actual = json!(answer);
        plain(&mut expected, "$HOME");
        plain(&mut actual, &home);
        // Vanish offers no way to send chats and logs to OpenAI.
        if let Some(commands) = expected["slashCommands"].as_array_mut() {
            commands.retain(|command| command["name"] != "feedback");
        }
        for value in [&mut expected, &mut actual] {
            let fields = value.as_object_mut().unwrap();
            for name in ["instanceId", "driver", "setup", "investigatesCheckout"] {
                fields.shift_remove(name);
            }
        }
        for (name, expected) in expected.as_object().unwrap() {
            if actual[name] != *expected {
                wrong.push(format!(
                    "{}: {name}\n  expected {expected}\n  actual   {}",
                    case["name"], actual[name]
                ));
            }
        }
        for (name, actual) in actual.as_object().unwrap() {
            if expected.get(name).is_none() {
                wrong.push(format!("{}: {name} only here: {actual}", case["name"]));
            }
        }
    }
    wrong
}

/// A folder for one scenario, and its settings with `$HOME` filled in.
struct Case {
    home: PathBuf,
    env: Env,
    instance: Instance,
}

fn case(folder: &Path, driver: &str, index: usize, case: &Value) -> Case {
    let home = folder.join(format!("{driver}-{index}"));
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    let mut env = environment(&home);
    for (name, value) in case["env"].as_object().into_iter().flatten() {
        env.insert(name.clone(), value.as_str().unwrap().to_owned());
    }
    for (path, contents) in case["files"].as_object().into_iter().flatten() {
        std::fs::write(home.join(path), contents.as_str().unwrap()).unwrap();
    }
    let mut config = json!({ "binaryPath": fake(driver) });
    for (name, value) in case["settings"].as_object().into_iter().flatten() {
        let quoted = Value::from(home.display().to_string()).to_string();
        let value = value.to_string().replace("$HOME", quoted.trim_matches('"'));
        config[name] = serde_json::from_str(&value).unwrap();
    }
    let kind = if driver == "claude" {
        "claudeAgent"
    } else {
        driver
    };
    Case {
        home,
        env,
        instance: instance(kind, &config),
    }
}

async fn compare<F>(driver: &str, check: impl Fn(Case, Value) -> F)
where
    F: Future<Output = ServerProvider> + Send + 'static,
{
    let folder = tempfile::tempdir().unwrap();
    let mut running = tokio::task::JoinSet::new();
    let scenarios = scenarios(driver);
    let mut answers = vec![None; scenarios.len()];
    let together = std::sync::Arc::new(tokio::sync::Semaphore::new(6));
    for (index, scenario) in scenarios.into_iter().enumerate() {
        let case = case(folder.path(), driver, index, &scenario);
        let home = case.home.display().to_string();
        let work = check(case, scenario);
        let together = together.clone();
        running.spawn(async move {
            let _turn = together.acquire_owned().await.unwrap();
            (index, work.await, home)
        });
    }
    while let Some(answer) = running.join_next().await {
        let (index, answer, home) = answer.unwrap();
        answers[index] = Some((answer, home));
    }
    let wrong = differences(driver, answers.into_iter().map(Option::unwrap).collect());
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

fn scenario_file(home: &Path, scenario: &Value) -> String {
    let path = home.join("scenario.json");
    std::fs::write(&path, scenario.to_string()).unwrap();
    path.display().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_accounts_look_as_recorded() {
    compare("codex", |mut case, scenario| {
        let file = scenario_file(&case.home, &scenario["scenario"]);
        case.env.insert("FAKE_CODEX".to_owned(), file);
        async move {
            let DriverSettings::Codex(settings) = &case.instance.settings else {
                panic!()
            };
            let account =
                CodexAccount::new(&case.instance, settings, &case.env, &case.home).unwrap();
            assert_eq!(account.environment()["GIT_TERMINAL_PROMPT"], "0");
            if !case.instance.enabled {
                return account.disabled(blank(&case.instance));
            }
            let answer = account.check(blank(&case.instance)).await;
            account.release().await;
            answer
        }
    })
    .await;
}

/// The worker with the fake Agent SDK.
pub(crate) fn fake_claude() -> vanish_claude::Claude {
    let hooks = tests_folder()
        .join("fake/hooks.mjs")
        .display()
        .to_string()
        .replace('\\', "/");
    let slash = if hooks.starts_with('/') { "" } else { "/" };
    vanish_claude::Claude::new(vanish_claude::WorkerConfig {
        runtime: "node".into(),
        runtime_args: vec!["--import".into(), format!("file://{slash}{hooks}").into()],
        script: tests_folder().join("../../vanish-claude/worker/worker.mjs"),
        idle_timeout: std::time::Duration::from_secs(1),
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_accounts_look_as_recorded() {
    let claude = fake_claude();
    compare("claude", |mut case, scenario| {
        let file = scenario_file(&case.home, &scenario);
        case.env.insert("FAKE_CLAUDE".to_owned(), file);
        let claude = claude.clone();
        async move {
            let DriverSettings::Claude(settings) = &case.instance.settings else {
                panic!()
            };
            let account =
                ClaudeAccount::new(&case.instance, settings, &case.env, claude, &case.home);
            assert_eq!(account.environment()["GIT_TERMINAL_PROMPT"], "0");
            if !case.instance.enabled {
                return account.disabled(blank(&case.instance));
            }
            account.check(blank(&case.instance), true).await
        }
    })
    .await;
}
