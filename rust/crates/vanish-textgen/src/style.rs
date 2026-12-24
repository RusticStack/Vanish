//! How the user wants commit messages written: `GitManager.resolveStylePolicy`.

use std::path::Path;

use tokio_util::sync::CancellationToken;
use vanish_contracts::{SourceControlWritingStyleMode, SourceControlWritingStyleSettings};
use vanish_git::text::js_trim;
use vanish_git::{Git, GitCommand};

/// A longer file is not sent: it would crowd out the change itself.
const MAX_FILE: u64 = 20_000;

const CONVENTIONAL: &str = "Use Conventional Commits when generating commit subjects. Prefer the narrowest accurate type and include a scope only when it is obvious from the diff. Start the description after the colon with a lowercase word, never a proper noun or acronym, because commitlint rejects a capitalized description.";
const AS_IN_REPOSITORY: &str =
    "Follow the repository's established commit message style when examples are available.";

/// The instructions for the user's style.
pub(crate) async fn instructions(
    style: &SourceControlWritingStyleSettings,
    git: &Git,
    cwd: &Path,
    for_claude: bool,
) -> String {
    match style.mode {
        SourceControlWritingStyleMode::ConventionalCommits => CONVENTIONAL.to_owned(),
        SourceControlWritingStyleMode::Custom => style.custom_instructions.clone(),
        SourceControlWritingStyleMode::RepoConventions => {
            let mut parts = vec![AS_IN_REPOSITORY.to_owned()];
            let subjects = recent_subjects(git, cwd).await;
            if !subjects.is_empty() {
                parts.push(format!(
                    "Recent commit subjects from this repository:\n{}",
                    subjects.join("\n")
                ));
            }
            let agents = own_file(cwd, "AGENTS.md").await;
            if !agents.is_empty() {
                parts.push(format!("Local AGENTS.md:\n{agents}"));
            }
            if for_claude {
                let claude = own_file(cwd, "CLAUDE.md").await;
                // It is often a link to or a copy of AGENTS.md.
                if !claude.is_empty() && claude != agents {
                    parts.push(format!("Local CLAUDE.md:\n{claude}"));
                }
            }
            parts.join("\n\n")
        }
    }
}

async fn recent_subjects(git: &Git, cwd: &Path) -> Vec<String> {
    let command = GitCommand::new("GitManager.readRecentCommitSubjects", cwd).args([
        "log",
        "-n",
        "20",
        "--no-merges",
        "--no-show-signature",
        "--encoding=UTF-8",
        "--pretty=format:%s",
    ]);
    let Ok(log) = git.run(command, &CancellationToken::new()).await else {
        return Vec::new();
    };
    log.stdout
        .split('\n')
        .map(js_trim)
        .filter(|subject| !subject.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A short file of the repository, or nothing when it is a link that leads out of it.
async fn own_file(cwd: &Path, name: &str) -> String {
    let read = async {
        let root = tokio::fs::canonicalize(cwd).await.ok()?;
        let path = tokio::fs::canonicalize(root.join(name)).await.ok()?;
        if !path.starts_with(&root) {
            return None;
        }
        let info = tokio::fs::metadata(&path).await.ok()?;
        if !info.is_file() || info.len() > MAX_FILE {
            return None;
        }
        tokio::fs::read(&path).await.ok()
    };
    let bytes = read.await.unwrap_or_default();
    js_trim(&String::from_utf8_lossy(&bytes)).to_owned()
}
