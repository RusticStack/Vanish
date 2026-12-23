//! The pull request template of a repository, read from a commit rather than the worktree, whose
//! paths could become symlinks between the check and the read.

use std::collections::HashSet;
use std::path::Path;

use tokio_util::sync::CancellationToken;
use vanish_git::{GitCommand, GitOutput};

use super::SourceControl;

const TEMPLATE_MAX_BYTES: usize = 8_000;
const LIST_MAX_BYTES: usize = 100_000;
const TRUNCATION_MARKER: &str = "[truncated]";
/// In the order GitHub's folders are preferred.
const LOCATIONS: [&str; 3] = [".github/", "", "docs/"];
const NAMES: [&str; 4] = [
    "pull_request_template.md",
    "PULL_REQUEST_TEMPLATE.md",
    "pull_request_template.txt",
    "PULL_REQUEST_TEMPLATE.txt",
];
const DIRECTORY: &str = "pull_request_template";

impl SourceControl {
    async fn template_git(&self, cwd: &Path, max: usize, args: &[&str]) -> Option<GitOutput> {
        let command = GitCommand::new("gitHubChangeRequestTemplate", cwd)
            .args(args)
            .allow_failure()
            .max_output(max);
        self.git.run(command, &CancellationToken::new()).await.ok()
    }

    /// The template new pull requests of this commit start from. `None` when there is none, when
    /// a folder offers several to choose from, or when git cannot read them.
    pub async fn change_request_template(&self, cwd: &Path, treeish: &str) -> Option<String> {
        if treeish.starts_with('-') {
            return None;
        }
        let paths: Vec<String> = LOCATIONS
            .iter()
            .flat_map(|location| NAMES.iter().map(move |name| format!("{location}{name}")))
            .collect();
        // `ls-tree` cannot match case-insensitively; `grep` finds the other spellings.
        let patterns: Vec<String> = paths
            .iter()
            .map(|path| format!(":(top,icase,literal){path}"))
            .chain(LOCATIONS.iter().flat_map(|location| {
                ["md", "txt"].map(|extension| {
                    format!(":(top,icase,glob){location}{DIRECTORY}/*.{extension}")
                })
            }))
            .collect();
        let mut args = vec![
            "grep",
            "-G",
            "--no-color",
            "-l",
            "-z",
            "--full-name",
            "--no-recurse-submodules",
            "-e",
            "^",
            treeish,
            "--",
        ];
        args.extend(patterns.iter().map(String::as_str));
        let prefix = format!("{treeish}:");
        // Status 1 means no template has content.
        let spelled: Vec<String> = self
            .template_git(cwd, LIST_MAX_BYTES, &args)
            .await
            .filter(|out| out.exit_code == 0 && !out.stdout_truncated)
            .map(|out| {
                out.stdout
                    .split('\0')
                    .filter_map(|path| path.strip_prefix(&prefix).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let mut seen = HashSet::new();
        let mut args = vec!["ls-tree", "-r", "-z", "--full-tree", treeish, "--"];
        args.extend(
            paths
                .iter()
                .chain(&spelled)
                .map(String::as_str)
                .filter(|path| seen.insert(*path)),
        );
        let listed = self.template_git(cwd, LIST_MAX_BYTES, &args).await?;
        if listed.exit_code != 0 || listed.stdout_truncated {
            return None;
        }
        // Regular files only, as (path, object).
        let entries: Vec<(&str, &str)> = listed
            .stdout
            .split('\0')
            .filter_map(|record| {
                let (meta, path) = record.split_once('\t')?;
                let mut meta = meta.split(' ');
                let (mode, kind, object) = (meta.next()?, meta.next()?, meta.next()?);
                (kind == "blob" && matches!(mode, "100644" | "100755")).then_some((path, object))
            })
            .collect();

        for location in LOCATIONS {
            let wanted: Vec<String> = NAMES
                .iter()
                .map(|name| format!("{location}{name}"))
                .collect();
            let exact = wanted
                .iter()
                .flat_map(|wanted| entries.iter().filter(move |(path, _)| path == wanted));
            let other = entries.iter().filter(|(path, _)| {
                !wanted.iter().any(|w| w == path)
                    && wanted.iter().any(|w| w.eq_ignore_ascii_case(path))
            });
            for (_, object) in exact.chain(other) {
                if let Some(template) = self.template_blob(cwd, object).await {
                    return Some(template);
                }
            }
        }
        for location in LOCATIONS {
            let folder = format!("{location}{DIRECTORY}/");
            let mut found = Vec::new();
            for (path, object) in &entries {
                let lower = path.to_ascii_lowercase();
                let Some(name) = lower.strip_prefix(&folder) else {
                    continue;
                };
                if name.contains('/') || !(name.ends_with(".md") || name.ends_with(".txt")) {
                    continue;
                }
                found.extend(self.template_blob(cwd, object).await);
                if found.len() > 1 {
                    return None;
                }
            }
            if let Some(template) = found.pop() {
                return Some(template);
            }
        }
        None
    }

    async fn template_blob(&self, cwd: &Path, object: &str) -> Option<String> {
        let out = self
            .template_git(cwd, TEMPLATE_MAX_BYTES, &["cat-file", "blob", object])
            .await
            .filter(|out| out.exit_code == 0 || out.stdout_truncated)?;
        let template = out.stdout.trim();
        if template.is_empty() {
            None
        } else if out.stdout_truncated && !template.ends_with(TRUNCATION_MARKER) {
            Some(format!("{template}\n\n{TRUNCATION_MARKER}"))
        } else {
            Some(template.to_owned())
        }
    }
}
