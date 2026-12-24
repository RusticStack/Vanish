//! A generator whose vendor programs are `fake/vendor.mjs`.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use tempfile::TempDir;
use vanish_contracts::{ModelSelection, ServerProvider, ServerSettings};
use vanish_git::{Git, GitOptions};
use vanish_github::{GhProgram, GitHub};
use vanish_textgen::{Accounts, Claude, Opened, Program, TextGenerator};

/// A program that runs a script of `fake/` with Node.
pub fn script(folder: &Path, name: &str, source: &str) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fake")
        .join(source);
    let source = source.display();
    let (path, text) = if cfg!(windows) {
        (
            folder.join(format!("{name}.cmd")),
            format!("@echo off\r\nnode \"{source}\" %*\r\nexit /b %ERRORLEVEL%\r\n"),
        )
    } else {
        (
            folder.join(name),
            format!("#!/bin/sh\nexec node \"{source}\" \"$@\"\n"),
        )
    };
    std::fs::write(&path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

pub fn selection(account: &str, model: &str, options: &Value) -> ModelSelection {
    let options: Vec<Value> = options
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, value)| json!({"id": id, "value": value}))
        .collect();
    serde_json::from_value(json!({"instanceId": account, "model": model, "options": options}))
        .unwrap()
}

pub fn account(driver: &str, more: Value) -> ServerProvider {
    let mut account = json!({
        "instanceId": driver,
        "driver": driver,
        "enabled": true,
        "installed": true,
        "version": null,
        "status": "ready",
        "auth": {"status": "authenticated"},
        "checkedAt": "2026-01-01T00:00:00.000Z",
        "models": [],
        "slashCommands": [],
        "skills": [],
    });
    let account_fields = account.as_object_mut().unwrap();
    account_fields.extend(more.as_object().unwrap().clone());
    serde_json::from_value(account).unwrap()
}

/// The user's settings, with `changes` to today's defaults.
pub fn settings(changes: Value) -> ServerSettings {
    let mut settings = serde_json::to_value(vanish_settings_defaults()).unwrap();
    let fields = settings.as_object_mut().unwrap();
    fields.extend(changes.as_object().unwrap().clone());
    serde_json::from_value(settings).unwrap()
}

fn vanish_settings_defaults() -> ServerSettings {
    serde_json::from_value(json!({})).unwrap()
}

#[derive(Debug, Clone)]
pub struct Opening {
    pub selection: ModelSelection,
    pub cwd: PathBuf,
    pub project: PathBuf,
}

/// What the user has: settings, accounts and one program for all of them.
pub struct Fakes {
    pub settings: ServerSettings,
    pub accounts: Vec<ServerProvider>,
    pub program: Program,
    pub opened: std::sync::Mutex<Vec<Opening>>,
    /// Whether an account's program is held at the moment.
    pub held: Arc<AtomicBool>,
}

struct Hold(Arc<AtomicBool>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The generator's hold on what the test also looks at.
pub struct User(Arc<Fakes>);

impl Accounts for User {
    fn snapshots(&self) -> Arc<[ServerProvider]> {
        self.0.accounts.clone().into()
    }

    fn settings(&self) -> Result<Arc<ServerSettings>, String> {
        Ok(Arc::new(self.0.settings.clone()))
    }

    async fn open(
        &self,
        selection: &ModelSelection,
        cwd: &Path,
        project: &Path,
    ) -> Result<Opened, String> {
        self.0.held.store(true, Ordering::SeqCst);
        self.0.opened.lock().unwrap().push(Opening {
            selection: selection.clone(),
            cwd: cwd.to_owned(),
            project: project.to_owned(),
        });
        Ok(Opened {
            program: self.0.program.clone(),
            hold: Box::new(Hold(Arc::clone(&self.0.held))),
        })
    }
}

pub struct Scene {
    pub folder: TempDir,
    pub fakes: Arc<Fakes>,
    pub texts: TextGenerator<User>,
}

impl Scene {
    /// `plan` is what the vendor's program answers, start by start.
    pub fn new(
        plan: &Value,
        settings: ServerSettings,
        accounts: Vec<ServerProvider>,
        program: impl FnOnce(&Path) -> Program,
    ) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        std::fs::create_dir(path.join("project")).unwrap();
        std::fs::write(path.join("plan.json"), plan.to_string()).unwrap();
        let fakes = Arc::new(Fakes {
            settings,
            accounts,
            program: program(path),
            opened: std::sync::Mutex::default(),
            held: Arc::default(),
        });
        let github = GitHub::new(GhProgram {
            program: script(path, "gh", "gh.mjs"),
            env: vec![("VANISH_FAKE", path.to_string_lossy().into_owned())],
        });
        let texts = TextGenerator::new(
            User(Arc::clone(&fakes)),
            Git::new(GitOptions::default()),
            github,
            path.join("titles"),
        );
        Self {
            folder,
            fakes,
            texts,
        }
    }

    pub fn project(&self) -> PathBuf {
        self.folder.path().join("project")
    }

    /// How the program was started, with `image` named as in the recordings.
    pub fn calls(&self, image: Option<&Path>) -> Vec<Value> {
        let calls = std::fs::read_to_string(self.folder.path().join("calls.jsonl"));
        calls
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let mut call: Value = serde_json::from_str(line).unwrap();
                for argument in call["argv"].as_array_mut().unwrap() {
                    if image.is_some_and(|image| *argument == *image.to_string_lossy()) {
                        *argument = "<image>".into();
                    }
                }
                call
            })
            .collect()
    }
}

/// Claude Code with a model that has no options.
pub fn claude(folder: &Path, model: &str) -> Claude {
    let mut env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    env.insert(
        "VANISH_FAKE".to_owned(),
        folder.to_string_lossy().into_owned(),
    );
    Claude {
        executable: script(folder, "claude", "vendor.mjs"),
        env,
        model: model.to_owned(),
        effort: Some("medium".to_owned()),
        thinking: None,
        fast_mode: false,
        ultracode: None,
        settings: serde_json::Map::new(),
    }
}

pub fn codex(folder: &Path) -> vanish_codex::Launch {
    let mut launch = vanish_codex::Launch::new(folder);
    launch.binary = script(folder, "codex", "vendor.mjs")
        .to_string_lossy()
        .into_owned();
    launch.env = vec![(
        "VANISH_FAKE".to_owned(),
        folder.to_string_lossy().into_owned(),
    )];
    launch
}
