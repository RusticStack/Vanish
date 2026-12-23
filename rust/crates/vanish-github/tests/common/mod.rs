//! A `GitHub` whose `gh` is `examples/fake_gh.rs`.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use serde_json::Value;
use tempfile::TempDir;
use vanish_github::pr::service::{ProjectRepository, PullRequestRef};
use vanish_github::{GhProgram, GitHub};

pub type Test = Result<(), Box<dyn std::error::Error>>;

pub struct Fake {
    pub dir: TempDir,
    pub github: GitHub,
}

/// Cargo builds examples next to the test binaries, at a depth that varies between versions.
fn program() -> PathBuf {
    let name = format!("fake_gh{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().unwrap_or_default();
    exe.ancestors()
        .map(|dir| dir.join("examples").join(&name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| name.into())
}

pub fn gh_program(dir: &Path, extra: Vec<(&'static str, String)>) -> GhProgram {
    let mut env = vec![("FAKE_GH_DIR", dir.to_string_lossy().into_owned())];
    env.extend(extra);
    GhProgram {
        program: program(),
        env,
    }
}

pub fn fake(routes: &Value) -> std::io::Result<Fake> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("routes.json"), routes.to_string())?;
    let github = GitHub::new(gh_program(dir.path(), Vec::new()));
    Ok(Fake { dir, github })
}

impl Fake {
    /// What `gh` was asked, without the local look at which account is signed in.
    pub fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|call| call["args"][0] == "api")
            .map(|call| {
                let args: Vec<&str> = call["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                format!(
                    "{} {}",
                    args.join(" "),
                    call["stdin"].as_str().unwrap_or_default()
                )
            })
            .collect()
    }

    pub fn count(&self, part: &str) -> usize {
        self.calls()
            .iter()
            .filter(|call| call.contains(part))
            .count()
    }

    pub fn forget(&self) {
        let _ = std::fs::remove_file(self.dir.path().join("calls.jsonl"));
    }
}

pub fn project(cwd: &Path, repository: &str) -> ProjectRepository {
    ProjectRepository {
        project_id: "p".into(),
        project_title: "Project".into(),
        cwd: cwd.to_path_buf(),
        host: "github.com".into(),
        repository: repository.into(),
    }
}

pub fn reference(repository: &str, number: u64) -> PullRequestRef {
    PullRequestRef {
        project_id: "p".into(),
        host: None,
        repository: repository.into(),
        number,
    }
}
