//! How a move runs git: one time limit for every step, and failures that name the step.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest as _, Sha256};
use tokio_util::sync::CancellationToken;

use super::error::MoveError;
use crate::driver::{classify_git_failure, failure_detail};
use crate::error::{OutputStream, VcsError};
use crate::git::{Git, GitCommand, GitOutput};

const OPERATION: &str = "MoveGit";
const STEP_TIMEOUT: Duration = Duration::from_secs(120);

/// Git, and the token that stops this piece of work.
#[derive(Debug, Clone, Copy)]
pub(super) struct Run<'a> {
    pub(super) git: &'a Git,
    pub(super) cancel: &'a CancellationToken,
}

pub(super) fn command<I, S>(cwd: &Path, args: I) -> GitCommand
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    GitCommand::new(OPERATION, cwd)
        .args(args)
        .timeout(STEP_TIMEOUT)
}

/// A status that takes no lock and prints nothing for a clean checkout.
pub(super) fn status(checkout: &Path, flags: [&str; 2]) -> GitCommand {
    command(
        checkout,
        [
            "--no-optional-locks",
            "-c",
            // A stash header is not a change in the working tree.
            "status.showStash=false",
            "status",
            "--porcelain=v2",
            "-z",
        ],
    )
    .args(flags)
    .env("GIT_OPTIONAL_LOCKS", "0")
}

/// The git command an argument list runs, without the options before it.
fn subcommand(args: &[OsString]) -> String {
    let mut args = args.iter().map(|arg| arg.to_string_lossy());
    while let Some(arg) = args.next() {
        match arg.as_ref() {
            "-c" | "--git-dir" => {
                args.next();
            }
            "--no-optional-locks" => {}
            name => return name.to_owned(),
        }
    }
    "git".to_owned()
}

/// Text without its last line end. Paths may start or end with a space.
fn line(text: &str) -> &str {
    let text = text.strip_suffix('\n').unwrap_or(text);
    text.strip_suffix('\r').unwrap_or(text)
}

impl<'a> Run<'a> {
    pub(super) fn new(git: &'a Git, cancel: &'a CancellationToken) -> Self {
        Self { git, cancel }
    }

    /// The user sees only the step; git's own reason goes to the log.
    fn step_failed(step: String, cause: VcsError) -> MoveError {
        if matches!(cause, VcsError::Cancelled) {
            return MoveError::Cancelled;
        }
        tracing::warn!(step, %cause, "a git step of a move failed");
        MoveError::failed(step, cause)
    }

    /// The failure of a command that was allowed to fail.
    pub(super) fn failed(cwd: &Path, step: &str, output: &GitOutput) -> MoveError {
        let command = format!("git {step}");
        let detail = failure_detail(classify_git_failure(&output.stderr));
        let cause = VcsError::exit(OPERATION, &command, cwd, output.exit_code, detail);
        Self::step_failed(step.to_owned(), cause)
    }

    pub(super) async fn run(self, command: GitCommand) -> Result<GitOutput, MoveError> {
        let step = subcommand(&command.args);
        self.git
            .run(command, self.cancel)
            .await
            .map_err(|cause| Self::step_failed(step, cause))
    }

    /// Hands every non-empty record of the output to `on_record`, however long the output is.
    pub(super) async fn records(
        self,
        command: GitCommand,
        separator: u8,
        mut on_record: impl FnMut(&str) + Send,
    ) -> Result<(), MoveError> {
        self.byte_records(command, separator, |record| {
            on_record(&String::from_utf8_lossy(record))
        })
        .await
    }

    /// Hash the names as Git writes them, before decoding. Stat-only index refreshes
    /// leave this digest alone, and two different non-UTF-8 names stay distinct.
    pub(super) async fn index_entries(
        self,
        root: &Path,
        env: &[(OsString, Option<OsString>)],
        mut entry: impl FnMut(&str) + Send,
    ) -> Result<[u8; 32], MoveError> {
        let listing = command(
            root,
            [
                "--no-optional-locks",
                "ls-files",
                "-v",
                "--stage",
                "-z",
                "--full-name",
            ],
        )
        .envs(env);
        let mut stamp = Sha256::new();
        self.byte_records(listing, 0, |record| {
            stamp.update(record);
            stamp.update([0]);
            entry(&String::from_utf8_lossy(record));
        })
        .await?;
        Ok(stamp.finalize().into())
    }

    async fn byte_records(
        self,
        command: GitCommand,
        separator: u8,
        mut on_record: impl FnMut(&[u8]) + Send,
    ) -> Result<(), MoveError> {
        let step = subcommand(&command.args);
        let mut pending = Vec::new();
        let mut sink = |stream: OutputStream, chunk: &[u8]| {
            if stream != OutputStream::Stdout {
                return;
            }
            let mut pieces = chunk.split(|byte| *byte == separator).peekable();
            while let Some(piece) = pieces.next() {
                pending.extend_from_slice(piece);
                // The last piece has no separator after it yet.
                if pieces.peek().is_some() {
                    if !pending.is_empty() {
                        on_record(&pending);
                    }
                    pending.clear();
                }
            }
        };
        self.git
            .run_streaming(command, &mut sink, self.cancel)
            .await
            .map_err(|cause| Self::step_failed(step, cause))?;
        if !pending.is_empty() {
            on_record(&pending);
        }
        Ok(())
    }

    /// The trimmed output.
    pub(super) async fn text<I, S>(self, cwd: &Path, args: I) -> Result<String, MoveError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = self.run(command(cwd, args)).await?;
        Ok(output.stdout.trim().to_owned())
    }

    /// The path `git rev-parse` answers.
    pub(super) async fn path(self, cwd: &Path, args: &[&str]) -> Result<PathBuf, MoveError> {
        let output = self.run(command(cwd, ["rev-parse"]).args(args)).await?;
        Ok(PathBuf::from(line(&output.stdout)))
    }

    /// The trimmed output, or `None` when git exits non-zero.
    pub(super) async fn answer<I, S>(self, cwd: &Path, args: I) -> Result<Option<String>, MoveError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = self.run(command(cwd, args).allow_failure()).await?;
        Ok((output.exit_code == 0).then(|| output.stdout.trim().to_owned()))
    }

    /// Whether git exits with zero.
    pub(super) async fn succeeds<I, S>(self, cwd: &Path, args: I) -> Result<bool, MoveError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Ok(self.answer(cwd, args).await?.is_some())
    }

    /// Whether the history of `newer` holds `older`.
    pub(super) async fn is_ancestor(
        self,
        cwd: &Path,
        older: &str,
        newer: &str,
    ) -> Result<bool, MoveError> {
        let ask = command(cwd, ["merge-base", "--is-ancestor", older, newer]).allow_failure();
        let output = self.run(ask).await?;
        match output.exit_code {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(Self::failed(cwd, "merge-base", &output)),
        }
    }

    /// Whether a checkout has changes a move would leave behind, whatever its config hides.
    pub(super) async fn has_changes(self, checkout: &Path) -> Result<bool, MoveError> {
        let flags = ["--ignore-submodules=none", "--untracked-files=normal"];
        let output = self.run(status(checkout, flags)).await?;
        Ok(!output.stdout.is_empty())
    }

    pub(super) async fn top_level(self, cwd: &Path) -> Result<PathBuf, MoveError> {
        self.path(cwd, &["--show-toplevel"]).await
    }

    /// `None` when `cwd` is not in a checkout.
    pub(super) async fn find_top_level(self, cwd: &Path) -> Result<Option<PathBuf>, MoveError> {
        let find = command(cwd, ["rev-parse", "--show-toplevel"]).allow_failure();
        let output = self.run(find).await?;
        Ok((output.exit_code == 0).then(|| PathBuf::from(line(&output.stdout))))
    }

    pub(super) async fn git_dir(self, cwd: &Path) -> Result<PathBuf, MoveError> {
        self.path(cwd, &["--path-format=absolute", "--git-dir"])
            .await
    }

    pub(super) async fn common_dir(self, cwd: &Path) -> Result<PathBuf, MoveError> {
        self.path(cwd, &["--path-format=absolute", "--git-common-dir"])
            .await
    }

    /// The address of a remote; `None` when there is none of that name.
    async fn remote_url(self, repository: &Path, name: &str) -> Result<Option<String>, MoveError> {
        let url = self.answer(repository, ["remote", "get-url", name]).await?;
        Ok(url.filter(|url| !url.is_empty()))
    }

    /// The remote the branch is set to pull from.
    pub(super) async fn configured_remote(
        self,
        repository: &Path,
        branch: Option<&str>,
    ) -> Result<Option<String>, MoveError> {
        let Some(branch) = branch else {
            return Ok(None);
        };
        let key = format!("branch.{branch}.remote");
        let name = self.answer(repository, ["config", "--get", &key]).await?;
        Ok(name.filter(|name| !name.is_empty()))
    }

    /// The first of `names` that is a remote here, with its address.
    pub(super) async fn first_remote(
        self,
        repository: &Path,
        names: impl IntoIterator<Item = String>,
    ) -> Result<Option<(String, String)>, MoveError> {
        for name in names {
            if let Some(url) = self.remote_url(repository, &name).await? {
                return Ok(Some((name, url)));
            }
        }
        Ok(None)
    }
}
