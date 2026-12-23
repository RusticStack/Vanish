//! Comparing checkpoints: patches, line counts, and which paths a turn itself wrote.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::{
    CheckpointRange, Checkpoints, DIFF_MAX_OUTPUT_BYTES, HEAD_MOVES_SCAN_LIMIT, excluded_pathspecs,
    or_else,
};
use crate::binary_format::is_binary_format;
use crate::collate::locale_compare;
use crate::error::VcsError;
use crate::git::{GitCommand, GitOutput};

const DIFF_OPERATION: &str = "GitVcsDriver.checkpoints.diffCheckpoints";
const AUTHORED_OPERATION: &str = "GitVcsDriver.checkpoints.listAuthoredPaths";
const REFS_PER_CALL: usize = 256;
const MERGE_CONCURRENCY: usize = 4;

/// The shape of a checkpoint diff.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DiffFormat {
    #[default]
    Patch,
    /// `git diff --numstat -z`.
    Numstat,
}

/// Which checkpoints to compare.
#[derive(Debug, Clone, Default)]
pub struct DiffInput {
    pub cwd: PathBuf,
    pub from_checkpoint_ref: String,
    pub to_checkpoint_ref: String,
    /// Compare from HEAD when `from_checkpoint_ref` is gone.
    pub fallback_from_to_head: bool,
    pub ignore_whitespace: bool,
    pub format: DiffFormat,
    /// Defaults to [`DIFF_MAX_OUTPUT_BYTES`].
    pub max_output_bytes: Option<usize>,
    /// Limits the diff to these exact paths. An empty list yields an empty diff.
    pub file_paths: Option<Vec<String>>,
    /// Folders below `cwd` left out, as in a capture.
    pub exclude_paths: Vec<String>,
    /// The refs' range as their capture returned it; the refs are then not read.
    pub range: Option<CheckpointRange>,
}

/// Which turn to read authorship for.
#[derive(Debug, Clone, Default)]
pub struct AuthoredPathsInput {
    pub cwd: PathBuf,
    pub from_checkpoint_ref: String,
    pub to_checkpoint_ref: String,
    pub range: Option<CheckpointRange>,
}

/// One file of a turn's diff.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSummary {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_path: Option<String>,
    pub additions: u64,
    pub deletions: u64,
}

/// The files of `git diff --numstat -z`, in the order clients list them.
#[must_use]
pub fn parse_numstat(numstat: &str) -> Vec<FileSummary> {
    let records: Vec<&str> = numstat.split('\0').collect();
    let count = |text: &str| {
        (text == "-" || (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())))
            .then(|| text.parse::<u64>().ok())
    };
    let mut files = Vec::new();
    let mut index = 0;
    while index < records.len() {
        let mut fields = records[index].splitn(3, '\t');
        let (additions, deletions, rest) = (fields.next(), fields.next(), fields.next());
        if let (Some(Some(additions)), Some(Some(deletions)), Some(rest)) =
            (additions.map(count), deletions.map(count), rest)
        {
            let mut path = rest;
            let mut previous_path = None;
            if path.is_empty() {
                previous_path = records
                    .get(index + 1)
                    .map(|previous| (*previous).to_owned());
                path = records.get(index + 2).copied().unwrap_or("");
                index += 2;
            }
            if !path.is_empty() {
                let binary = additions.is_none() || is_binary_format(path);
                files.push(FileSummary {
                    path: path.to_owned(),
                    previous_path,
                    additions: additions.filter(|_| !binary).unwrap_or(0),
                    deletions: deletions.filter(|_| !binary).unwrap_or(0),
                });
            }
        }
        index += 1;
    }
    files.sort_by(|left, right| locale_compare(&left.path, &right.path));
    files
}

/// Whether a changed file came from Git (a pull or a checkout) rather than from the turn.
#[must_use]
pub fn is_git_import(file: &FileSummary, authored: Option<&HashSet<String>>) -> bool {
    authored.is_some_and(|authored| {
        !authored.contains(&file.path)
            && file
                .previous_path
                .as_ref()
                .is_none_or(|previous| !authored.contains(previous))
    })
}

/// A `log --walk-reflogs --format=%H %gD %gs` line.
struct ReflogEntry<'a> {
    commit: &'a str,
    fetched: bool,
    subject: &'a str,
}

fn parse_reflog_entry(line: &str) -> ReflogEntry<'_> {
    let mut parts = line.splitn(3, ' ');
    let commit = parts.next().unwrap_or("");
    let selector = parts.next().unwrap_or("");
    ReflogEntry {
        commit,
        fetched: selector.starts_with("refs/remotes/"),
        subject: parts.next().unwrap_or(""),
    }
}

/// Reflog subjects that only point a ref at an existing commit. Anything else counts as creating
/// one, so an unknown subject keeps its commit attributed.
fn only_moves_ref(subject: &str) -> bool {
    if subject.is_empty() {
        return true;
    }
    let lower = subject.to_ascii_lowercase();
    let starts_word = |word: &str| {
        lower
            .strip_prefix(word)
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
    };
    if ["checkout", "reset", "branch", "clone", "fetch"]
        .iter()
        .any(|word| starts_word(word))
    {
        return true;
    }
    // `rebase (finish): …`: the action before the first colon ends with the step.
    if ["(start): ", "(finish): ", "(abort): ", "(reset): "]
        .iter()
        .any(|step| {
            lower
                .find(step)
                .is_some_and(|at| !lower[..at + step.len() - 2].contains(':'))
        })
    {
        return true;
    }
    ["merge", "pull", "rebase", "cherry-pick"]
        .iter()
        .any(|word| starts_word(word))
        && lower
            .strip_suffix(": fast-forward")
            .is_some_and(|rest| !rest.contains(['(', ')']))
}

fn is_local_creation(entry: &ReflogEntry<'_>) -> bool {
    !entry.fetched && !only_moves_ref(entry.subject)
}

fn lines(text: &str) -> Vec<String> {
    text.split('\n')
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The stdin of a command reading one revision per line.
fn revisions<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let mut input = items.into_iter().collect::<Vec<_>>().join("\n");
    input.push('\n');
    input
}

fn supports_remerge_diff(version: &str) -> bool {
    let Some(numbers) = version.strip_prefix("git version ") else {
        return false;
    };
    let mut parts = numbers.split('.');
    let major: Option<u32> = parts.next().and_then(|part| part.parse().ok());
    let minor: Option<u32> = parts.next().and_then(|part| {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    });
    match (major, minor) {
        (Some(major), Some(minor)) => major > 2 || (major == 2 && minor >= 36),
        _ => false,
    }
}

struct Refs {
    revision_args: Vec<&'static str>,
    refs: Vec<String>,
}

impl Checkpoints {
    async fn supports_remerge(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<bool, VcsError> {
        let cached = *self
            .state
            .remerge_supported
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(supported) = cached {
            return Ok(supported);
        }
        let command = GitCommand::new("GitVcsDriver.version", cwd).arg("version");
        let version = self.run(command, cancel).await.map(|out| Some(out.stdout));
        let Some(version) = or_else(version, None)? else {
            return Ok(false);
        };
        let supported = supports_remerge_diff(&version);
        *self
            .state
            .remerge_supported
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(supported);
        Ok(supported)
    }

    /// A checkpoint taken after a branch switch has a second parent: the checkpoint before it
    /// with the switch applied, which is where that turn started. Others start at `from`.
    async fn resolve_turn_start(
        &self,
        cwd: &Path,
        from: &str,
        to: &str,
        cancel: &CancellationToken,
    ) -> Result<String, VcsError> {
        let command = GitCommand::new("GitVcsDriver.checkpoints.resolveTurnStart", cwd)
            .args(["-c", "log.showSignature=false", "log", "--no-walk=unsorted"])
            .arg("--format=%H %P")
            .arg(format!("{from}^{{commit}}"))
            .arg(format!("{to}^2"))
            .allow_failure();
        let output = self.run(command, cancel).await?;
        let mut rows = output.stdout.trim_end().split('\n');
        let from_line = rows.next().unwrap_or("");
        let mut start = rows.next().unwrap_or("").split(' ');
        let commit = start.next().unwrap_or("");
        let started_from = start.nth(1);
        Ok(
            if output.exit_code == 0 && started_from == from_line.split(' ').next() {
                commit.to_owned()
            } else {
                from.to_owned()
            },
        )
    }

    /// The patch or line counts between two checkpoints.
    ///
    /// # Errors
    /// If either side is missing or git fails.
    pub async fn diff(&self, input: &DiffInput) -> Result<String, VcsError> {
        if input.file_paths.as_ref().is_some_and(Vec::is_empty) {
            return Ok(String::new());
        }
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        let cwd = input.cwd.as_path();
        let exclusions = excluded_pathspecs(&input.exclude_paths);
        let mut from = match &input.range {
            Some(range) => range.from.clone(),
            None => {
                self.resolve_turn_start(
                    cwd,
                    &input.from_checkpoint_ref,
                    &input.to_checkpoint_ref,
                    &cancel,
                )
                .await?
            }
        };
        if input.fallback_from_to_head
            && input.range.is_none()
            && self
                .resolve_checkpoint(cwd, &input.from_checkpoint_ref, &cancel)
                .await?
                .is_none()
        {
            let Some(head) = self.resolve_head(cwd, &cancel).await? else {
                return Err(VcsError::exit(
                    DIFF_OPERATION,
                    "git diff",
                    cwd,
                    1,
                    "Checkpoint ref is unavailable for diff operation.",
                ));
            };
            from = head;
        }
        let to = input
            .range
            .as_ref()
            .map_or(input.to_checkpoint_ref.as_str(), |range| &range.to);
        let numstat = input.format == DiffFormat::Numstat;
        let mut command = GitCommand::new(DIFF_OPERATION, cwd)
            // Not --no-relative, which Git before 2.28 rejects.
            .args([
                "-c",
                "diff.relative=false",
                "-c",
                "diff.suppressBlankEmpty=false",
                "diff",
            ])
            .args(if numstat {
                ["--numstat", "-z"].as_slice()
            } else {
                ["--patch"].as_slice()
            })
            .args([
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--submodule=short",
                "--src-prefix=a/",
                "--dst-prefix=b/",
            ]);
        if input.ignore_whitespace {
            command = command.arg("--ignore-all-space");
        }
        command = command
            .arg(format!("{from}^{{commit}}"))
            .arg(format!("{to}^{{commit}}"));
        // Paths are repository-relative, while cwd can be a subdirectory.
        match &input.file_paths {
            Some(files) => {
                command = command
                    .arg("--")
                    .args(files.iter().map(|file| format!(":(top,literal){file}")))
                    .args(&exclusions);
            }
            None if !exclusions.is_empty() => {
                command = command.args(["--", ":(top)"]).args(&exclusions);
            }
            None => {}
        }
        command = command
            .allow_failure()
            .max_output(input.max_output_bytes.unwrap_or(DIFF_MAX_OUTPUT_BYTES));
        if numstat {
            command = command.fail_on_output_limit();
        }
        let output = self.run(command, &cancel).await?;
        if output.exit_code != 0 {
            let detail = output.stderr.trim();
            return Err(VcsError::exit(
                DIFF_OPERATION,
                "git diff",
                cwd,
                output.exit_code,
                if detail.is_empty() {
                    "Checkpoint ref is unavailable for diff operation."
                } else {
                    detail
                },
            ));
        }
        Ok(output.stdout)
    }

    /// The paths the turn itself changed, leaving out what a pull or checkout brought in. `None`
    /// when HEAD did not move, so every changed path is the turn's.
    ///
    /// # Errors
    /// If git cannot compare the checkpoints.
    pub async fn authored_paths(
        &self,
        input: &AuthoredPathsInput,
    ) -> Result<Option<HashSet<String>>, VcsError> {
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        let authored = Authored {
            checkpoints: self,
            cwd: &input.cwd,
            cancel: &cancel,
        };
        authored.paths(input).await
    }
}

struct Authored<'a> {
    checkpoints: &'a Checkpoints,
    cwd: &'a Path,
    cancel: &'a CancellationToken,
}

impl Authored<'_> {
    async fn run(&self, command: GitCommand) -> Result<GitOutput, VcsError> {
        self.checkpoints.run(command, self.cancel).await
    }

    /// Non-empty output lines.
    async fn lines(&self, args: &[&str], stdin: Option<String>) -> Result<Vec<String>, VcsError> {
        let mut command = GitCommand::new(AUTHORED_OPERATION, self.cwd)
            // log.showSignature prints verification text into the output.
            .args(["-c", "log.showSignature=false"])
            .args(args)
            .max_output(DIFF_MAX_OUTPUT_BYTES)
            .fail_on_output_limit();
        if let Some(stdin) = stdin {
            command = command.stdin(stdin);
        }
        Ok(lines(&self.run(command).await?.stdout))
    }

    /// The paths a diff or log command names.
    async fn names(&self, args: &[&str], stdin: Option<String>) -> Result<Vec<String>, VcsError> {
        let mut command = GitCommand::new(AUTHORED_OPERATION, self.cwd)
            .args(["-c", "diff.relative=false", "-c", "log.showSignature=false"])
            .args(args)
            .args(["--name-only", "-z", "--no-renames", "--no-ext-diff"])
            .max_output(DIFF_MAX_OUTPUT_BYTES)
            .fail_on_output_limit();
        if let Some(stdin) = stdin {
            command = command.stdin(stdin);
        }
        Ok(self
            .run(command)
            .await?
            .stdout
            .split('\0')
            .map(str::to_owned)
            .collect())
    }

    /// Refs under `namespace` that contain any of `commits`. Only the oldest commits of the set are
    /// passed on, since a ref containing a descendant also contains its ancestors.
    async fn refs_containing(
        &self,
        commits: &HashSet<String>,
        namespace: &'static str,
    ) -> Result<Refs, VcsError> {
        let roots: Vec<String> = self
            .lines(
                &["rev-list", "--no-walk=unsorted", "--parents", "--stdin"],
                Some(revisions(commits.iter().map(String::as_str))),
            )
            .await?
            .into_iter()
            .filter_map(|line| {
                let mut ids = line.split(' ');
                let commit = ids.next()?.to_owned();
                (!ids.any(|parent| commits.contains(parent))).then_some(commit)
            })
            .collect();
        let mut refs = Vec::new();
        let mut seen = HashSet::new();
        for chunk in roots.chunks(REFS_PER_CALL) {
            let mut command = GitCommand::new(AUTHORED_OPERATION, self.cwd)
                .args(["for-each-ref", "--format=%(refname)"]);
            for commit in chunk {
                command = command.args(["--contains", commit]);
            }
            let command = command
                .arg(namespace)
                .max_output(DIFF_MAX_OUTPUT_BYTES)
                .fail_on_output_limit();
            let output = self.run(command).await?;
            // A ref name that is not UTF-8 would not survive the round trip, so Git lists them.
            if output.stdout_invalid_utf8 {
                return Ok(Refs {
                    revision_args: vec![if namespace == "refs/heads" {
                        "--branches"
                    } else {
                        "--remotes"
                    }],
                    refs: Vec::new(),
                });
            }
            refs.extend(
                lines(&output.stdout)
                    .into_iter()
                    .filter(|name| seen.insert(name.clone())),
            );
        }
        Ok(Refs {
            revision_args: Vec::new(),
            refs,
        })
    }

    async fn walk_reflogs(
        &self,
        captured_at: &str,
        revision_args: &[&str],
        refs: &[String],
    ) -> Result<Vec<String>, VcsError> {
        // With --walk-reflogs, --max-age compares each entry's own time. Walking many reflogs at
        // once slows down quadratically with the refs passed, so only the relevant ones go in.
        let max_age = format!("--max-age={captured_at}");
        let mut args = vec!["log", "--walk-reflogs"];
        args.extend_from_slice(revision_args);
        args.extend([
            max_age.as_str(),
            "--format=%H %gD %gs",
            // A listed ref may be pruned before this walk reads it.
            "--ignore-missing",
            "--stdin",
        ]);
        self.lines(&args, Some(revisions(refs.iter().map(String::as_str))))
            .await
    }

    /// A commit is an import when a fetch delivered it since the previous checkpoint and no
    /// reflog shows this repository creating it.
    async fn imported_commits(
        &self,
        candidates: &HashSet<String>,
        captured_at: &str,
        start_head: &str,
    ) -> Result<HashSet<String>, VcsError> {
        let remote = self.refs_containing(candidates, "refs/remotes").await?;
        if remote.revision_args.is_empty() && remote.refs.is_empty() {
            return Ok(HashSet::new());
        }
        // A push records commits this repository already had.
        let fetched_tips: HashSet<String> = self
            .walk_reflogs(captured_at, &remote.revision_args, &remote.refs)
            .await?
            .iter()
            .map(|line| parse_reflog_entry(line))
            .filter(|entry| entry.fetched && entry.subject != "update by push")
            .map(|entry| entry.commit.to_owned())
            .collect();
        if fetched_tips.is_empty() {
            return Ok(fetched_tips);
        }
        let exclude = format!("^{start_head}");
        let fetched: HashSet<String> = self
            .lines(
                &["rev-list", &format!("--max-age={captured_at}"), "--stdin"],
                Some(revisions(
                    fetched_tips
                        .iter()
                        .map(String::as_str)
                        .chain([exclude.as_str()]),
                )),
            )
            .await?
            .into_iter()
            .filter(|commit| candidates.contains(commit))
            .collect();
        if fetched.is_empty() {
            return Ok(fetched);
        }
        // Fetching another branch can deliver a commit made here and pushed. Every worktree's
        // HEAD reflog is read, since a detached HEAD may have moved off the commit it made;
        // --all with refs/* excluded yields exactly those HEADs.
        let local = self.refs_containing(&fetched, "refs/heads").await?;
        let mut args = vec!["--exclude=refs/*", "--all"];
        args.extend(local.revision_args.iter().copied());
        let created: HashSet<String> = self
            .walk_reflogs(captured_at, &args, &local.refs)
            .await?
            .iter()
            .map(|line| parse_reflog_entry(line))
            .filter(is_local_creation)
            .map(|entry| entry.commit.to_owned())
            .collect();
        Ok(fetched
            .into_iter()
            .filter(|commit| !created.contains(commit))
            .collect())
    }

    /// Paths more than one parent of a merge changed since the merge base.
    async fn merge_shared_paths(&self, merge: String) -> Result<Vec<String>, VcsError> {
        let parents: Vec<&str> = merge.split(' ').skip(1).collect();
        let mut args = vec!["merge-base", "--octopus"];
        args.extend(parents.iter().copied());
        // Unrelated histories have no merge base; the combined diff still applies.
        let base = or_else(self.lines(&args, None).await, Vec::new())?;
        let Some(base) = base.first() else {
            return Ok(Vec::new());
        };
        let mut counts: HashMap<String, usize> = HashMap::new();
        for parent in parents {
            let changed: HashSet<String> = self
                .names(&["diff", base, parent], None)
                .await?
                .into_iter()
                .filter(|path| !path.is_empty())
                .collect();
            for path in changed {
                *counts.entry(path).or_default() += 1;
            }
        }
        Ok(counts
            .into_iter()
            .filter_map(|(path, count)| (count > 1).then_some(path))
            .collect())
    }

    async fn commit_paths(
        &self,
        args: &[&str],
        stdin: Option<String>,
        remerge: bool,
    ) -> Result<Vec<String>, VcsError> {
        let mut log = vec!["log"];
        log.extend_from_slice(args);
        log.push("--format=");
        // Remerge diffs keep merge conflict fixes while leaving out clean upstream changes.
        if remerge {
            log.push("--diff-merges=remerge");
            return self.names(&log, stdin).await;
        }
        // Older Git gets dense combined diffs, which miss a conflict resolved to one side's
        // version, so paths several parents changed are kept too.
        log.push("--cc");
        let mut paths = self.names(&log, stdin.clone()).await?;
        let mut merges = vec!["rev-list", "--merges", "--parents"];
        merges.extend_from_slice(args);
        let merges = self.lines(&merges, stdin).await?;
        for chunk in merges.chunks(MERGE_CONCURRENCY) {
            for merge in chunk {
                paths.extend(self.merge_shared_paths(merge.clone()).await?);
            }
        }
        Ok(paths)
    }

    async fn paths(&self, input: &AuthoredPathsInput) -> Result<Option<HashSet<String>>, VcsError> {
        let (turn_start, to, captured_at, start_head, end_head) = match &input.range {
            Some(range) => (
                range.from.clone(),
                range.to.clone(),
                range.from_captured_at.clone(),
                range.start_head.clone(),
                range.end_head.clone(),
            ),
            None => {
                let start = self
                    .checkpoints
                    .resolve_turn_start(
                        self.cwd,
                        &input.from_checkpoint_ref,
                        &input.to_checkpoint_ref,
                        self.cancel,
                    )
                    .await?;
                let command = GitCommand::new(AUTHORED_OPERATION, self.cwd)
                    .args(["log", "--no-walk=unsorted", "--format=%ct %P"])
                    .arg(format!("{start}^{{commit}}"))
                    .arg(format!("{}^{{commit}}", input.to_checkpoint_ref));
                let heads = self.run(command).await?;
                let mut rows = heads.stdout.trim_end().split('\n');
                let mut from = rows.next().unwrap_or("").split(' ');
                let captured_at = from.next().unwrap_or("").to_owned();
                let start_head = from.next().unwrap_or("").to_owned();
                let end_head = rows
                    .next()
                    .unwrap_or("")
                    .split(' ')
                    .nth(1)
                    .unwrap_or("")
                    .to_owned();
                (
                    start,
                    input.to_checkpoint_ref.clone(),
                    captured_at,
                    start_head,
                    end_head,
                )
            }
        };
        if start_head.is_empty() || end_head.is_empty() || start_head == end_head {
            return Ok(None);
        }
        let remerge = self
            .checkpoints
            .supports_remerge(self.cwd, self.cancel)
            .await?;
        let max_age = format!("--max-age={captured_at}");
        let recent_range = format!("{start_head}..{end_head}");
        let back_range = format!("{end_head}..{start_head}");
        let turn_start = format!("{turn_start}^{{commit}}");
        let to = format!("{to}^{{commit}}");
        let recent_args = ["rev-list", max_age.as_str(), recent_range.as_str()];
        let start_args = ["diff", start_head.as_str(), turn_start.as_str()];
        let end_args = ["diff", end_head.as_str(), to.as_str()];
        let back_args = [back_range.as_str()];
        let (recent, start_paths, end_paths, back_paths) = tokio::join!(
            self.lines(&recent_args, None),
            self.names(&start_args, None),
            self.names(&end_args, None),
            self.commit_paths(&back_args, None, remerge),
        );
        let recent = recent?;
        let mut paths: Vec<String> = start_paths?;
        paths.extend(end_paths?);
        paths.extend(back_paths?);

        // Local creation evidence already overrides fetched history in the full scan.
        let mut unproven: HashSet<String> = recent.iter().cloned().collect();
        if !recent.is_empty() && recent.len() <= HEAD_MOVES_SCAN_LIMIT {
            let probe = GitCommand::new(AUTHORED_OPERATION, self.cwd)
                .args(["-c", "log.showSignature=false", "log", "--walk-reflogs"])
                .arg(format!("--max-count={HEAD_MOVES_SCAN_LIMIT}"))
                .arg("HEAD")
                .arg(format!("--since=@{captured_at}"))
                .arg("--format=%H %gD %gs")
                .max_output(DIFF_MAX_OUTPUT_BYTES)
                .fail_on_output_limit()
                .timeout(Duration::from_secs(1));
            match self.run(probe).await {
                Ok(output) => {
                    for line in output.stdout.lines() {
                        let entry = parse_reflog_entry(line);
                        if is_local_creation(&entry) {
                            unproven.remove(entry.commit);
                        }
                    }
                }
                Err(VcsError::Cancelled) => return Err(VcsError::Cancelled),
                Err(error) => {
                    tracing::debug!(%error, "local authorship probe failed; using full reflogs");
                }
            }
        }
        // Without readable reflogs every recent commit stays attributed.
        let imported = if unproven.is_empty() {
            HashSet::new()
        } else {
            or_else(
                self.imported_commits(&unproven, &captured_at, &start_head)
                    .await,
                HashSet::new(),
            )?
        };
        let own: Vec<&str> = recent
            .iter()
            .map(String::as_str)
            .filter(|commit| !imported.contains(*commit))
            .collect();
        if !own.is_empty() {
            paths.extend(
                self.commit_paths(
                    &["--no-walk=unsorted", "--stdin"],
                    Some(revisions(own)),
                    remerge,
                )
                .await?,
            );
        }
        Ok(Some(
            paths.into_iter().filter(|path| !path.is_empty()).collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(path: &str, previous: Option<&str>, additions: u64, deletions: u64) -> FileSummary {
        FileSummary {
            path: path.to_owned(),
            previous_path: previous.map(str::to_owned),
            additions,
            deletions,
        }
    }

    #[test]
    fn numstat_files_are_sorted_with_their_counts() {
        assert_eq!(
            parse_numstat("0\t2\tsrc/b.ts\x002\t1\ta.txt\0"),
            [
                summary("a.txt", None, 2, 1),
                summary("src/b.ts", None, 0, 2)
            ]
        );
    }

    #[test]
    fn numstat_keeps_both_paths_of_renames_and_copies() {
        let numstat = "0\t0\t\0src/old.ts\0src/new.ts\x002\t1\t\0src/source.ts\0src/copied.ts\x001\t0\tother.ts\0";
        assert_eq!(
            parse_numstat(numstat),
            [
                summary("other.ts", None, 1, 0),
                summary("src/copied.ts", Some("src/source.ts"), 2, 1),
                summary("src/new.ts", Some("src/old.ts"), 0, 0),
            ]
        );
    }

    #[test]
    fn only_ref_moves_leave_a_commit_unclaimed() {
        for subject in [
            "",
            "checkout: moving from main to feature",
            "reset: moving to HEAD~1",
            "branch: Created from HEAD",
            "clone: from url",
            "fetch -q: fast-forward",
            "rebase (start): checkout origin/main",
            "rebase (finish): returning to refs/heads/main",
            "pull: Fast-forward",
            "merge origin/main: Fast-forward",
        ] {
            assert!(only_moves_ref(subject), "{subject:?}");
        }
        for subject in [
            "commit: work",
            "commit (amend): work",
            "merge origin/main: Merge made by the 'ort' strategy.",
            "pull --rebase (pick): work",
            "cherry-pick: work",
            "commit: pull: fast-forward",
            "something new",
        ] {
            assert!(!only_moves_ref(subject), "{subject:?}");
        }
    }

    #[test]
    fn remerge_diff_needs_git_2_36() {
        assert!(supports_remerge_diff("git version 2.36.0"));
        assert!(supports_remerge_diff("git version 3.0.1.windows.1\n"));
        assert!(!supports_remerge_diff("git version 2.35.9"));
        assert!(!supports_remerge_diff("unexpected"));
    }
}
