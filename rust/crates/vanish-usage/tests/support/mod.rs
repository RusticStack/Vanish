//! Shared by the tests: a stand-in for the rest of the server, and transcripts on disk.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use vanish_contracts::{ServerSettings, UsageSummaryInput};
use vanish_usage::{CodexTurn, Config, Host, Usage};

pub struct Stand {
    pub settings: Mutex<ServerSettings>,
    pub turns: Vec<CodexTurn>,
}

impl Host for Stand {
    fn settings(&self) -> Result<ServerSettings, String> {
        Ok(self.settings.lock().unwrap().clone())
    }

    fn codex_turns(&self, ids: &[String]) -> Result<Vec<CodexTurn>, String> {
        Ok(self
            .turns
            .iter()
            .filter(|turn| ids.contains(&turn.native_turn_id))
            .cloned()
            .collect())
    }
}

/// A home folder of its own, so no test reads this computer's transcripts.
pub struct Home {
    _dir: tempfile::TempDir,
    pub path: PathBuf,
}

impl Home {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dunce::canonicalize(dir.path()).unwrap();
        Self { _dir: dir, path }
    }

    pub fn text(&self) -> String {
        self.path.to_string_lossy().replace('\\', "/")
    }

    /// Settings from JSON with `$HOME` standing for this folder.
    pub fn settings(&self, settings: &Value) -> ServerSettings {
        serde_json::from_str(&settings.to_string().replace("$HOME", &self.text())).unwrap()
    }

    pub fn write(&self, relative: &str, content: &[u8]) {
        let path = self.path.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    pub fn state_dir(&self) -> PathBuf {
        self.path.join("state").join("userdata")
    }

    /// The service with a saved price table and no address to fetch one from.
    pub fn usage(&self, settings: ServerSettings, turns: Vec<CodexTurn>, rates: &Value) -> Usage {
        let state = self.state_dir();
        std::fs::create_dir_all(&state).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        std::fs::write(
            state.join("usage-model-rates.json"),
            json!({"fetchedAtMs": u64::try_from(now).unwrap(), "document": rates}).to_string(),
        )
        .unwrap();
        let mut config = Config::new(
            state,
            self.path.join("state"),
            self.path.clone(),
            "usage-test-host".to_owned(),
        );
        config.env = [
            ("HOME".to_owned(), self.path.display().to_string()),
            (
                "ANTIGRAVITY_DATA_DIR".to_owned(),
                self.path.join("antigravity").display().to_string(),
            ),
        ]
        .into();
        config.rate_sources = Vec::new();
        Usage::new(
            config,
            Arc::new(Stand {
                settings: Mutex::new(settings),
                turns,
            }),
        )
    }
}

pub fn input(value: &Value) -> UsageSummaryInput {
    serde_json::from_value(value.clone()).unwrap()
}

/// Lets tests take a path below the home folder.
pub fn below(home: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(home.to_path_buf(), |path, part| path.join(part))
}

pub fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Every difference between two answers; money and other fractions compare within rounding.
pub fn differences(at: &str, expected: &Value, actual: &Value, out: &mut Vec<String>) {
    match (expected, actual) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            if (a - b).abs() > 1e-9 * a.abs().max(1.0) {
                out.push(format!("{at}: {a} != {b}"));
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                out.push(format!("{at}: {} items != {} items", a.len(), b.len()));
            }
            for (index, (a, b)) in a.iter().zip(b).enumerate() {
                differences(&format!("{at}[{index}]"), a, b, out);
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            for key in a.keys().chain(b.keys().filter(|key| !a.contains_key(*key))) {
                let none = Value::Null;
                differences(
                    &format!("{at}.{key}"),
                    a.get(key).unwrap_or(&none),
                    b.get(key).unwrap_or(&none),
                    out,
                );
            }
        }
        _ if expected == actual => {}
        _ => out.push(format!("{at}: {expected} != {actual}")),
    }
}
