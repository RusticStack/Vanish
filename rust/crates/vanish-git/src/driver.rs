//! The state the ref, branch, sync and worktree operations share, and how each of their git
//! commands runs: the driver's environment, hook limits, locks and error classification.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use regex::Regex;
use tokio::sync::{OnceCell, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

use crate::error::{GitCommandError, GitFailureReason, VcsError};
use crate::git::{ChunkSink, EnvChanges, Git, GitCommand, GitOutput, Lane, chomp};
use crate::hooks::{HookPolicy, PushHooks};
use crate::paths;
use crate::refs::SnapshotCache;
use crate::status::RefsGenerations;
pub(crate) use crate::text::{trim_ascii, utf16_len};
use crate::worktree::IndexRefresh;

pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const DEFAULT_MAX_OUTPUT_BYTES: usize = 1_000_000;
const PATHS_CACHE_CAPACITY: usize = 2_048;
const PATHS_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const PATHS_REFRESH_COALESCE_TTL: Duration = Duration::from_secs(5);
const NON_REPOSITORY_PATHS_TTL: Duration = Duration::from_secs(1);
const CONFIG_LOCK_RETRIES: usize = 10;
const CONFIG_LOCK_RETRY_DELAY: Duration = Duration::from_millis(50);
const UNFINISHED_WORKTREE_RETRY_DELAY: Duration = Duration::from_millis(50);

/// A regular expression compiled once. The patterns are literals, so compiling cannot fail for
/// any input; a mistake in one shows as the tests of its classification failing.
pub(crate) type Pattern = LazyLock<Option<Regex>>;

macro_rules! pattern {
    ($name:ident, $source:expr) => {
        static $name: $crate::driver::Pattern =
            std::sync::LazyLock::new(|| regex::Regex::new($source).ok());
    };
}
pub(crate) use pattern;

pub(crate) fn is_match(pattern: &Pattern, text: &str) -> bool {
    pattern.as_ref().is_some_and(|regex| regex.is_match(text))
}

/// Why a client's git operation failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DriverError {
    /// The error clients see.
    #[error(transparent)]
    Git(Box<GitCommandError>),
    /// The repository's push hooks are not the ones that were approved; nothing was pushed.
    #[error("{error}")]
    PushHooksUnapproved {
        error: Box<GitCommandError>,
        /// What would run now.
        hooks: Box<PushHooks>,
    },
    #[error("Nothing to commit in {operation} ({cwd}): {detail}")]
    NothingToCommit {
        operation: &'static str,
        cwd: String,
        detail: String,
    },
    /// The caller stopped waiting.
    #[error("VCS operation was cancelled")]
    Cancelled,
}

impl DriverError {
    /// The `_tag` the TypeScript contracts give this error.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Git(_) | Self::PushHooksUnapproved { .. } => "GitCommandError",
            Self::NothingToCommit { .. } => "GitNothingToCommitError",
            Self::Cancelled => "Interrupted",
        }
    }

    /// The wire form of a failed git command.
    #[must_use]
    pub fn command_error(&self) -> Option<&GitCommandError> {
        match self {
            Self::Git(error) | Self::PushHooksUnapproved { error, .. } => Some(error),
            Self::NothingToCommit { .. } | Self::Cancelled => None,
        }
    }

    /// The short explanation.
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Self::NothingToCommit { detail, .. } => detail.clone(),
            other => other
                .command_error()
                .map_or_else(|| other.to_string(), |error| error.detail.clone()),
        }
    }

    pub(crate) fn exit_code(&self) -> Option<i32> {
        self.command_error().and_then(|error| error.exit_code)
    }

    pub(crate) fn reason(&self) -> Option<GitFailureReason> {
        self.command_error().and_then(|error| error.reason)
    }
}

impl From<GitCommandError> for DriverError {
    fn from(error: GitCommandError) -> Self {
        Self::Git(Box::new(error))
    }
}

/// The result of a driver operation.
pub type Result<T, E = DriverError> = std::result::Result<T, E>;

/// Where the server keeps what the driver creates.
#[derive(Debug, Clone)]
pub struct DriverPaths {
    /// New worktrees go here unless a setting names another folder.
    pub worktrees_dir: PathBuf,
    /// What "~" in that setting means.
    pub home_dir: PathBuf,
}

/// Mutexes that exist only while someone holds or waits for them.
#[derive(Debug)]
pub(crate) struct KeyedLocks<K>(Mutex<HashMap<K, Weak<tokio::sync::Mutex<()>>>>);

impl<K> Default for KeyedLocks<K> {
    fn default() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

impl<K: Eq + Hash> KeyedLocks<K> {
    pub(crate) fn get(&self, key: K) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
            return lock;
        }
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(key, Arc::downgrade(&lock));
        lock
    }

    pub(crate) async fn lock(
        &self,
        key: K,
        cancel: &CancellationToken,
    ) -> Result<OwnedMutexGuard<()>> {
        let lock = self.get(key);
        tokio::select! {
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            guard = lock.lock_owned() => Ok(guard),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Shared {
    shared_config_locks: KeyedLocks<PathBuf>,
    /// Keyed by common directory and branch.
    pub(crate) creation_locks: KeyedLocks<String>,
    pub(crate) pull_locks: KeyedLocks<PathBuf>,
    pub(crate) fetch_locks: KeyedLocks<(PathBuf, String)>,
    paths: Mutex<HashMap<PathBuf, (Option<RepositoryPaths>, Instant)>>,
    pub(crate) snapshots: SnapshotCache,
    pub(crate) index_refreshes: Mutex<HashMap<PathBuf, IndexRefresh>>,
    pub(crate) remote_head_refreshed: Mutex<HashMap<(PathBuf, String), Instant>>,
    version: OnceCell<String>,
}

/// Refs, branches, worktrees, fetch and pull through the user's git. Clones share locks and caches.
#[derive(Debug, Clone)]
pub struct GitDriver {
    git: Git,
    pub(crate) shared: Arc<Shared>,
    pub(crate) paths: Arc<DriverPaths>,
    pub(crate) refs_generations: RefsGenerations,
    hooks: HookPolicy,
}

/// Where a directory sits in its repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositoryPaths {
    pub(crate) common_dir: PathBuf,
    pub(crate) git_dir: Option<PathBuf>,
    pub(crate) physical_cwd: Option<PathBuf>,
    pub(crate) worktree_root: Option<PathBuf>,
    pub(crate) is_at_repository_root: Option<bool>,
}

/// One git command of the driver.
#[derive(Debug, Clone)]
#[must_use]
pub(crate) struct Cmd {
    pub(crate) operation: &'static str,
    pub(crate) cwd: PathBuf,
    pub(crate) args: Vec<OsString>,
    env: EnvChanges,
    /// Config added through the environment, which leaves the arguments as they are.
    config: Vec<(String, String)>,
    stdin: Option<Vec<u8>>,
    allow_failure: bool,
    /// `None` lets the command run until it ends or is cancelled.
    timeout: Option<Duration>,
    max_output: usize,
    truncate: bool,
    fallback_detail: Option<String>,
    writes_shared_config: bool,
    retries_unfinished_worktree: bool,
}

impl Cmd {
    pub(crate) fn new<I, S>(operation: &'static str, cwd: impl Into<PathBuf>, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Self {
            operation,
            cwd: cwd.into(),
            args: args
                .into_iter()
                .map(|arg| arg.as_ref().to_owned())
                .collect(),
            env: Vec::new(),
            config: Vec::new(),
            stdin: None,
            allow_failure: false,
            timeout: Some(DEFAULT_TIMEOUT),
            max_output: DEFAULT_MAX_OUTPUT_BYTES,
            truncate: false,
            fallback_detail: None,
            writes_shared_config: false,
            retries_unfinished_worktree: false,
        }
    }

    pub(crate) fn env(mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((name.as_ref().to_owned(), Some(value.as_ref().to_owned())));
        self
    }

    pub(crate) fn envs(mut self, changes: &[(OsString, Option<OsString>)]) -> Self {
        self.env.extend_from_slice(changes);
        self
    }

    pub(crate) fn config(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.config.push((key.into(), value.into()));
        self
    }

    pub(crate) fn stdin(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(input.into());
        self
    }

    pub(crate) fn allow_failure(mut self) -> Self {
        self.allow_failure = true;
        self
    }

    pub(crate) fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub(crate) fn no_timeout(mut self) -> Self {
        self.timeout = None;
        self
    }

    /// Fails once a stream passes `bytes`.
    pub(crate) fn max_output(mut self, bytes: usize) -> Self {
        self.max_output = bytes;
        self
    }

    /// Keeps the first bytes of a stream past the limit instead of failing.
    pub(crate) fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    /// The explanation shown when the command exits non-zero.
    pub(crate) fn fallback(mut self, detail: impl Into<String>) -> Self {
        self.fallback_detail = Some(detail.into());
        self
    }

    /// Writes .git/config, which every worktree shares and Git locks without waiting.
    pub(crate) fn writes_shared_config(mut self) -> Self {
        self.writes_shared_config = true;
        self
    }

    pub(crate) fn retries_unfinished_worktree(mut self) -> Self {
        self.retries_unfinished_worktree = true;
        self
    }

    /// An error naming this command.
    pub(crate) fn error(&self, detail: impl Into<String>) -> GitCommandError {
        GitCommandError {
            argument_count: Some(self.args.len()),
            ..GitCommandError::new(self.operation, &self.cwd, detail)
        }
    }

    /// The error of this command having run and failed.
    pub(crate) fn failed(&self, output: &GitOutput, detail: impl Into<String>) -> GitCommandError {
        GitCommandError {
            exit_code: Some(output.exit_code),
            stdout_length: Some(utf16_len(&output.stdout)),
            stderr_length: Some(utf16_len(&output.stderr)),
            ..self.error(detail)
        }
    }
}

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T> {
    // The task only fails if it panicked or the runtime is shutting down.
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| DriverError::Cancelled)
}

pub(crate) async fn path_exists(path: &Path) -> bool {
    tokio::fs::try_exists(path).await.unwrap_or(false)
}

/// `Some` when the directory resolves.
pub(crate) async fn canonical(path: &Path) -> Option<PathBuf> {
    let path = path.to_path_buf();
    blocking(move || dunce::canonicalize(path)).await.ok()?.ok()
}

pub(crate) fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

// Stderr can echo credentials from argv and URLs; fixed patterns classify it without passing the
// matched text on.
pattern!(ANSI_COLOR, r"\x1b\[[0-9;]*m");
pattern!(DIAGNOSTIC_LINE, r"(?i)^(?:fatal|error):|^!\s|^\s+!\s");
pattern!(
    SSH_REFUSAL,
    r"(?i)Permission denied \((?:publickey|password|keyboard-interactive)|Permission denied, please try again|Host key verification failed"
);
pattern!(
    NOT_A_COMMIT,
    r"(?im)^error: .+(?:, not a commit|expected commit type)"
);
pattern!(TAG_CLOBBER, r"(?i)would clobber existing tag");
pattern!(
    IN_WORKTREE,
    r"(?i)is already (?:used by worktree at|checked out at)"
);
pattern!(BRANCH_EXISTS, r"(?i)a branch named .+ already exists");
pattern!(
    REF_CONFLICT,
    r"(?i)'refs/[^'\n]+' exists; cannot create 'refs/"
);
pattern!(
    CONFIG_LOCKED,
    r"(?i)could not lock config file .+: File exists"
);
pattern!(
    AUTHENTICATION,
    r"(?i)(?:authentication failed|could not read Username|could not read Password|permission denied \([a-z-]+(?:,[a-z-]+)*\)|permission denied, please try again)"
);
pattern!(HOST_KEY, r"(?i)host key verification failed");
pattern!(
    UNREACHABLE,
    r"(?i)(?:could not read from remote repository|does not appear to be a git repository|repository .+ not found)"
);
pattern!(
    PATH_EXISTS,
    r"(?i)fatal: '[^']+' already exists|destination path .+ already exists"
);
pattern!(
    REF_NOT_FOUND,
    r"(?im)^fatal: (?:invalid reference: |not a valid object name|needed a single revision|bad revision |'.+' is not a commit and a branch '.+' cannot be created from it)"
);
pattern!(
    PUSH_REJECTED_REMOTE,
    r"(?im)^[ \t]*![ \t]+\[remote rejected\]"
);
pattern!(
    PUSH_REJECTED_NON_FF,
    r"(?im)^[ \t]*![ \t]+\[rejected\][^\n]*\((?:non-fast-forward|fetch first)\)[\s\S]*^error: failed to push some refs"
);
pattern!(
    UNFINISHED_WORKTREE,
    r"^(?:Preparing worktree [^\n]*\n)?fatal: failed to read (?:[^\n]*/)?worktrees/[^/\n]+/commondir: [^\n]*\n?$"
);

/// Whether Git's message says the directory is not in a repository.
#[must_use]
pub fn is_non_repository_stderr(stderr: &str) -> bool {
    let lower = stderr.to_lowercase();
    // Git 2.56+ reports a `.git` file pointing nowhere with the second wording.
    lower.contains("not a git repository")
        || lower.contains("gitfile does not point to a valid repository")
}

/// The fixed reason a failed command's stderr gives, if any.
#[must_use]
pub fn classify_git_failure(stderr: &str) -> Option<GitFailureReason> {
    use GitFailureReason as Reason;
    // `color.ui` set to always puts color codes before Git's diagnostic prefixes.
    let plain = ANSI_COLOR
        .as_ref()
        .map_or_else(|| stderr.into(), |ansi| ansi.replace_all(stderr, ""));
    // Only Git's own prefixes are trusted: hooks can write anything, and `remote:` is them too.
    let diagnostics = plain
        .lines()
        .filter(|line| {
            is_match(&DIAGNOSTIC_LINE, line)
                || (!line.starts_with("remote:") && is_match(&SSH_REFUSAL, line))
        })
        .collect::<Vec<_>>()
        .join("\n");
    if diagnostics.is_empty() {
        return None;
    }
    if is_non_repository_stderr(&diagnostics) {
        return Some(Reason::NotARepository);
    }
    let patterns: [(&Pattern, Reason); 12] = [
        (&TAG_CLOBBER, Reason::TagWouldBeClobbered),
        (&IN_WORKTREE, Reason::BranchCheckedOutInWorktree),
        (&BRANCH_EXISTS, Reason::BranchAlreadyExists),
        (&REF_CONFLICT, Reason::RefNameConflict),
        (&CONFIG_LOCKED, Reason::ConfigLocked),
        (&AUTHENTICATION, Reason::AuthenticationFailed),
        (&HOST_KEY, Reason::HostKeyUnverified),
        (&UNREACHABLE, Reason::RemoteUnreachable),
        (&PATH_EXISTS, Reason::PathAlreadyExists),
        (&REF_NOT_FOUND, Reason::RefNotFound),
        (&PUSH_REJECTED_REMOTE, Reason::PushRejectedByRemote),
        (&PUSH_REJECTED_NON_FF, Reason::PushRejectedNonFastForward),
    ];
    patterns.into_iter().find_map(|(pattern, reason)| {
        // Objects that exist but are no commit share the missing-ref message.
        let not_a_commit = reason == Reason::RefNotFound && is_match(&NOT_A_COMMIT, &diagnostics);
        (is_match(pattern, &diagnostics) && !not_a_commit).then_some(reason)
    })
}

/// The sentence shown for a failure with that reason.
pub(crate) fn failure_detail(reason: Option<GitFailureReason>) -> &'static str {
    match reason {
        Some(GitFailureReason::PushRejectedByRemote) => {
            "The remote rejected the push. Push this branch from a terminal to see the server's message."
        }
        Some(GitFailureReason::PushRejectedNonFastForward) => {
            "The remote has commits this branch doesn't have. Pull or rebase, then push again."
        }
        Some(GitFailureReason::ConfigLocked) => {
            "Another Git process kept the repository's config locked. Wait for it to finish, then retry."
        }
        _ => "Git command exited with a non-zero status.",
    }
}

impl GitDriver {
    #[must_use]
    pub fn new(git: Git, paths: DriverPaths) -> Self {
        Self {
            git,
            shared: Arc::new(Shared::default()),
            paths: Arc::new(paths),
            refs_generations: RefsGenerations::default(),
            hooks: HookPolicy::All,
        }
    }

    /// The process runner behind the driver, for questions it has no method for.
    #[must_use]
    pub fn git(&self) -> &Git {
        &self.git
    }

    /// Shares [`Status::refs_generations`](crate::status::Status::refs_generations), so that a
    /// branch list is read again when status sees refs move, and status hears of changes made
    /// here.
    #[must_use]
    pub fn with_refs_generations(self, refs_generations: RefsGenerations) -> Self {
        Self {
            refs_generations,
            ..self
        }
    }

    /// The same driver, limiting the repository's hooks.
    #[must_use]
    pub fn with_hooks(&self, hooks: HookPolicy) -> Self {
        Self {
            hooks,
            ..self.clone()
        }
    }

    /// The same driver, taking process slots from another lane.
    #[must_use]
    pub fn in_lane(&self, lane: Lane) -> Self {
        Self {
            git: self.git.in_lane(lane),
            ..self.clone()
        }
    }

    pub(crate) fn git(&self) -> &Git {
        &self.git
    }

    pub(crate) fn environment(&self, name: &str) -> Option<OsString> {
        self.git.environment(&[], name)
    }

    /// Runs a command as given, with no hook limit, failing only if git itself could not.
    async fn spawn(
        &self,
        cmd: &Cmd,
        sink: Option<&mut ChunkSink<'_>>,
        cancel: &CancellationToken,
    ) -> Result<GitOutput> {
        // Concurrent status polls must not take index.lock to save refreshed indexes.
        let mut env: EnvChanges = vec![("GIT_OPTIONAL_LOCKS".into(), Some("0".into()))];
        env.extend(cmd.env.iter().cloned());
        let mut config: Vec<(&str, &OsStr)> = cmd
            .config
            .iter()
            .map(|(key, value)| (key.as_str(), OsStr::new(value)))
            .collect();
        if cfg!(windows) {
            // Windows Git needs this beyond 260 characters, whatever the OS setting says.
            config.push(("core.longpaths", OsStr::new("true")));
        }
        if !config.is_empty() {
            let added = self.git.config_env(&env, &config);
            env.extend(added);
        }
        let mut command = GitCommand::new(cmd.operation, &cmd.cwd)
            .args(&cmd.args)
            .envs(&env)
            .allow_failure()
            .timeout(cmd.timeout.unwrap_or(Duration::MAX))
            .max_output(cmd.max_output);
        if let Some(input) = &cmd.stdin {
            command = command.stdin(input.clone());
        }
        if !cmd.truncate {
            command = command.fail_on_output_limit();
        }
        // A long command takes no slot, so it never holds up the short ones.
        let long = cmd.timeout.is_none_or(|timeout| timeout > DEFAULT_TIMEOUT);
        let git = if long {
            self.git.in_lane(Lane::CheckpointPreparation)
        } else {
            self.git.clone()
        };
        let output = match sink {
            Some(sink) => git.run_streaming(command, sink, cancel).await,
            None => git.run(command, cancel).await,
        };
        let output = output.map_err(|error| match error {
            VcsError::Cancelled => DriverError::Cancelled,
            VcsError::Spawn { .. } => cmd.error("Failed to spawn Git process.").into(),
            VcsError::Timeout { .. } => cmd.error("Git command timed out.").into(),
            VcsError::OutputRead { .. } => cmd.error("Failed to read Git process output.").into(),
            VcsError::OutputLimit {
                max_bytes,
                observed_bytes,
                ..
            } => GitCommandError {
                output_length: Some(observed_bytes),
                ..cmd.error(format!(
                    "Git output exceeded {max_bytes} bytes and was truncated."
                ))
            }
            .into(),
            VcsError::MissingExitCode { .. } => {
                cmd.error("Failed to read Git process exit code.").into()
            }
            other => cmd.error(other.detail()).into(),
        })?;
        // `git -C` answers for a missing directory where starting git inside it would fail.
        if output.exit_code != 0 && !cmd.cwd.is_dir() {
            return Err(cmd.error("Failed to spawn Git process.").into());
        }
        Ok(output)
    }

    /// Applies the hook limit and runs, without the shared config lock.
    async fn exec_unlocked(
        &self,
        cmd: &Cmd,
        sink: Option<&mut ChunkSink<'_>>,
        cancel: &CancellationToken,
    ) -> Result<GitOutput> {
        if self.hooks == HookPolicy::All {
            return self.spawn(cmd, sink, cancel).await;
        }
        let mut limited = cmd.clone();
        for name in self.configured_hooks(&cmd.cwd, cancel).await? {
            limited
                .config
                .push((format!("hook.{name}.enabled"), "false".to_owned()));
        }
        // On the command line, which every Git reads and which wins over all other config.
        limited
            .args
            .splice(0..0, ["-c".into(), "core.hooksPath=/dev/null".into()]);
        self.spawn(&limited, sink, cancel).await
    }

    /// The hooks Git's configuration defines, which Git 2.54+ runs beside the hook files.
    async fn configured_hooks(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>> {
        let mut cmd = Cmd::new(
            "GitVcsDriver.configuredHooks",
            cwd,
            [
                "config",
                "--null",
                "--get-regexp",
                r"^hook\..+\.(command|event|enabled)$",
            ],
        );
        // `git config` alone reads only the file `GIT_CONFIG` names.
        cmd.env.push(("GIT_CONFIG".into(), None));
        let listed = self.spawn(&cmd, None, cancel).await?;
        if listed.exit_code == 1 && listed.stdout.is_empty() {
            return Ok(Vec::new());
        }
        let unreadable = || GitCommandError {
            exit_code: Some(listed.exit_code),
            ..cmd.error("Could not read the hooks in Git's configuration.")
        };
        if listed.exit_code != 0 || listed.stdout_truncated {
            return Err(unreadable().into());
        }
        // (name, has a command, has events)
        let mut hooks: Vec<(&str, bool, bool)> = Vec::new();
        for record in listed.stdout.split('\0').filter(|r| !r.is_empty()) {
            let (key, value) = match record.split_once('\n') {
                Some((key, value)) => (key, Some(value)),
                None => (record, None),
            };
            let parsed = key
                .strip_prefix("hook.")
                .and_then(|rest| rest.rsplit_once('.'))
                .filter(|(name, field)| {
                    !name.is_empty() && matches!(*field, "command" | "event" | "enabled")
                });
            let Some((name, field)) = parsed else {
                return Err(unreadable().into());
            };
            let at = hooks
                .iter()
                .position(|(existing, ..)| *existing == name)
                .unwrap_or_else(|| {
                    hooks.push((name, false, false));
                    hooks.len() - 1
                });
            match field {
                "command" => hooks[at].1 = value.is_some_and(|value| !value.is_empty()),
                // An empty value clears the events before it.
                "event" => hooks[at].2 = value != Some(""),
                _ => {}
            }
        }
        Ok(hooks
            .into_iter()
            .filter(|(_, command, events)| *command || *events)
            .map(|(name, ..)| name.to_owned())
            .collect())
    }

    /// Runs a command, handing its output to `sink` as it arrives.
    pub(crate) async fn exec_streaming(
        &self,
        cmd: &Cmd,
        mut sink: Option<&mut ChunkSink<'_>>,
        cancel: &CancellationToken,
    ) -> Result<GitOutput> {
        // Outside the process slot: resolving the repository may itself need one.
        let _config_lock = if cmd.writes_shared_config {
            self.lock_shared_config(&cmd.cwd, cancel).await?
        } else {
            None
        };
        let mut output = match &mut sink {
            Some(sink) => self.exec_unlocked(cmd, Some(&mut **sink), cancel).await?,
            None => self.exec_unlocked(cmd, None, cancel).await?,
        };
        if cmd.retries_unfinished_worktree
            && output.exit_code != 0
            && is_match(
                &UNFINISHED_WORKTREE,
                &format!("{}{}", output.stdout, output.stderr),
            )
        {
            tokio::time::sleep(UNFINISHED_WORKTREE_RETRY_DELAY).await;
            output = self.exec_unlocked(cmd, sink, cancel).await?;
        }
        if cmd.allow_failure || output.exit_code == 0 {
            return Ok(output);
        }
        let reason = classify_git_failure(&output.stderr);
        let detail = cmd
            .fallback_detail
            .clone()
            .unwrap_or_else(|| failure_detail(reason).to_owned());
        Err(GitCommandError {
            reason,
            ..cmd.failed(&output, detail)
        }
        .into())
    }

    /// Serializes writers of the repository's shared config; no lock outside a repository.
    pub(crate) async fn lock_shared_config(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<OwnedMutexGuard<()>>> {
        match self.repository_paths(cwd, false, cancel).await {
            Ok(Some(paths)) => Ok(Some(
                self.shared
                    .shared_config_locks
                    .lock(paths.common_dir, cancel)
                    .await?,
            )),
            Err(DriverError::Cancelled) => Err(DriverError::Cancelled),
            Ok(None) | Err(_) => Ok(None),
        }
    }

    pub(crate) async fn exec(&self, cmd: Cmd, cancel: &CancellationToken) -> Result<GitOutput> {
        self.exec_streaming(&cmd, None, cancel).await
    }

    /// For writes that are safe to repeat: Git never waits for .git/config.lock, and git run
    /// outside the server, such as an agent's, can hold it.
    pub(crate) async fn exec_retrying_config_lock(
        &self,
        cmd: Cmd,
        cancel: &CancellationToken,
    ) -> Result<GitOutput> {
        let mut result = self.exec_streaming(&cmd, None, cancel).await;
        for _ in 0..CONFIG_LOCK_RETRIES {
            let locked = result
                .as_ref()
                .is_err_and(|error| error.reason() == Some(GitFailureReason::ConfigLocked));
            if !locked {
                break;
            }
            tokio::time::sleep(CONFIG_LOCK_RETRY_DELAY).await;
            result = self.exec_streaming(&cmd, None, cancel).await;
        }
        result
    }

    /// Stdout of a command that must succeed.
    pub(crate) async fn stdout(&self, cmd: Cmd, cancel: &CancellationToken) -> Result<String> {
        Ok(self.exec(cmd, cancel).await?.stdout)
    }

    /// Whether a command exits zero.
    pub(crate) async fn succeeds(&self, cmd: Cmd, cancel: &CancellationToken) -> Result<bool> {
        Ok(self.exec(cmd.allow_failure(), cancel).await?.exit_code == 0)
    }

    /// The value of a config key, trimmed; `None` when unset or empty.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn read_config_value(
        &self,
        cwd: &Path,
        key: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let cmd = Cmd::new(
            "GitVcsDriver.readConfigValue",
            cwd,
            ["config", "--get", key],
        )
        .allow_failure();
        let stdout = self.stdout(cmd, cancel).await?;
        let value = trim_ascii(&stdout);
        Ok((!value.is_empty()).then(|| value.to_owned()))
    }

    /// Sets a repository config key, waiting out another writer's lock.
    ///
    /// # Errors
    /// If git cannot write the config.
    pub async fn write_config_value(
        &self,
        cwd: &Path,
        key: &str,
        value: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let cmd = Cmd::new("GitVcsDriver.writeConfigValue", cwd, ["config", key, value])
            .writes_shared_config();
        self.exec_retrying_config_lock(cmd, cancel).await?;
        Ok(())
    }

    /// Whether the installed git is at least 2.`minor`.
    pub(crate) async fn git_at_least(
        &self,
        cwd: &Path,
        minor: u32,
        cancel: &CancellationToken,
    ) -> bool {
        let version = self
            .shared
            .version
            .get_or_try_init(|| async {
                let cmd = Cmd::new("GitVcsDriver.version", cwd, ["version"]);
                self.stdout(cmd, cancel).await
            })
            .await;
        version.is_ok_and(|output| version_at_least(output, minor))
    }

    // Repository layout.

    fn cached_paths(&self, key: &Path, max_age: Duration) -> Option<Option<RepositoryPaths>> {
        let cache = self
            .shared
            .paths
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (paths, at) = cache.get(key)?;
        let ttl = if paths.is_some() {
            max_age
        } else {
            NON_REPOSITORY_PATHS_TTL
        };
        (at.elapsed() < ttl).then(|| paths.clone())
    }

    pub(crate) fn forget_repository_paths(&self, cwd: &Path) {
        self.shared
            .paths
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&paths::resolve(cwd, cwd));
    }

    /// The layout of the repository `cwd` is in; `None` outside one. `refresh` asks for one read
    /// in the last few seconds rather than in the last minutes.
    pub(crate) async fn repository_paths(
        &self,
        cwd: &Path,
        refresh: bool,
        cancel: &CancellationToken,
    ) -> Result<Option<RepositoryPaths>> {
        let key = paths::resolve(cwd, cwd);
        let max_age = if refresh {
            PATHS_REFRESH_COALESCE_TTL
        } else {
            PATHS_CACHE_TTL
        };
        if let Some(cached) = self.cached_paths(&key, max_age) {
            return Ok(cached);
        }
        let read = self.read_repository_paths(&key, cancel).await?;
        let mut cache = self
            .shared
            .paths
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= PATHS_CACHE_CAPACITY
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(key, _)| key.clone())
        {
            cache.remove(&oldest);
        }
        cache.insert(key, (read.clone(), Instant::now()));
        Ok(read)
    }

    /// As [`Self::repository_paths`], reading again when a path alias now resolves elsewhere.
    pub(crate) async fn checkout_repository_paths(
        &self,
        cwd: &Path,
        refresh: bool,
        cancel: &CancellationToken,
    ) -> Result<Option<RepositoryPaths>> {
        let repository = self.repository_paths(cwd, refresh, cancel).await?;
        let Some(known) = repository.as_ref().and_then(|r| r.physical_cwd.as_ref()) else {
            return Ok(repository);
        };
        match canonical(cwd).await {
            Some(now) if now != *known => {
                self.forget_repository_paths(cwd);
                self.repository_paths(cwd, false, cancel).await
            }
            _ => Ok(repository),
        }
    }

    /// Git reports relative paths from the physical cwd, which can differ from a symlink.
    pub(crate) async fn resolve_git_dir_output(&self, cwd: &Path, output: &str) -> PathBuf {
        let physical = canonical(cwd).await.unwrap_or_else(|| cwd.to_path_buf());
        let resolved = paths::resolve(&physical, output);
        canonical(&resolved).await.unwrap_or(resolved)
    }

    /// The repository's common git directory; `None` outside a repository.
    pub(crate) async fn read_common_dir(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<PathBuf>> {
        let cmd = Cmd::new(
            "GitVcsDriver.resolveRepositoryPaths.commonDir",
            cwd,
            ["rev-parse", "--git-common-dir"],
        )
        .allow_failure();
        let output = self.exec_unlocked(&cmd, None, cancel).await?;
        if output.exit_code != 0 {
            if is_non_repository_stderr(output.stderr.trim()) {
                return Ok(None);
            }
            return Err(cmd
                .failed(&output, "Failed to resolve the Git common directory.")
                .into());
        }
        Ok(Some(
            self.resolve_git_dir_output(cwd, chomp(&output.stdout))
                .await,
        ))
    }

    /// As [`Self::read_common_dir`], for work that only makes sense inside a repository.
    pub(crate) async fn common_dir(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<PathBuf> {
        match self.repository_paths(cwd, false, cancel).await? {
            Some(paths) => Ok(paths.common_dir),
            None => {
                let cmd = Cmd::new(
                    "GitVcsDriver.resolveGitCommonDir",
                    cwd,
                    ["rev-parse", "--git-common-dir"],
                );
                Err(cmd
                    .error("Cannot resolve a Git common directory outside a repository.")
                    .into())
            }
        }
    }

    pub(crate) async fn worktree_root(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<PathBuf>> {
        let cmd = Cmd::new(
            "GitVcsDriver.resolveRepositoryPaths.worktreeRoot",
            cwd,
            ["rev-parse", "--show-toplevel"],
        )
        .allow_failure();
        let output = self.exec_unlocked(&cmd, None, cancel).await?;
        // Whitespace before the one newline belongs to the path.
        let root = chomp(&output.stdout);
        Ok((output.exit_code == 0 && !root.is_empty()).then(|| paths::resolve(cwd, root)))
    }

    async fn read_repository_paths(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<RepositoryPaths>> {
        let cmd = Cmd::new(
            "GitVcsDriver.resolveRepositoryPaths.layout",
            cwd,
            [
                "rev-parse",
                "--git-common-dir",
                "--show-toplevel",
                "--absolute-git-dir",
            ],
        )
        .allow_failure();
        // Not through `exec`, which comes back here for the config lock.
        let layout = match self.exec_unlocked(&cmd, None, cancel).await {
            Ok(layout) => layout,
            Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
            // A directory that is gone is no repository.
            Err(error) if cwd.is_dir() => return Err(error),
            Err(_) => return Ok(None),
        };
        // `--show-toplevel` fails in a bare repository, and a newline in a path splits further.
        let fields: Vec<&str> = chomp(&layout.stdout).split('\n').collect();
        let whole = layout.exit_code == 0
            && fields.len() == 3
            && fields.iter().all(|field| !field.is_empty());
        let common_dir = if whole {
            Some(self.resolve_git_dir_output(cwd, fields[0]).await)
        } else {
            self.read_common_dir(cwd, cancel).await?
        };
        let Some(common_dir) = common_dir else {
            return Ok(None);
        };
        let worktree_root = if whole {
            Some(paths::resolve(cwd, fields[1]))
        } else if layout.exit_code == 0 {
            self.worktree_root(cwd, cancel).await?
        } else {
            None
        };
        // Git reports physical roots, so project aliases are resolved before comparing.
        let physical_cwd = match worktree_root {
            Some(_) => canonical(cwd).await,
            None => None,
        };
        let is_at_repository_root = worktree_root
            .as_deref()
            .zip(physical_cwd.as_deref())
            .map(|(root, physical)| same_path(root, physical));
        Ok(Some(RepositoryPaths {
            common_dir,
            git_dir: (whole && Path::new(fields[2]).is_absolute())
                .then(|| paths::resolve(cwd, fields[2])),
            physical_cwd,
            worktree_root,
            is_at_repository_root,
        }))
    }
}

/// Whether two absolute paths name the same entry by spelling; Windows ignores case.
pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    paths::is_within(left, right) && paths::is_within(right, left)
}

/// Parses "git version 2.24.3" or "git version 2.45.1.windows.1".
fn version_at_least(output: &str, minor: u32) -> bool {
    let Some(rest) = output.strip_prefix("git version ") else {
        return false;
    };
    let mut parts = rest.split('.').map(|part| {
        let digits = part.len() - part.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        part[..digits].parse::<u32>().ok()
    });
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), Some(found)) => major > 2 || (major == 2 && found >= minor),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_only_gits_own_diagnostics() {
        let reason = classify_git_failure;
        assert_eq!(
            reason("remote: Permission denied (publickey)\n"),
            None,
            "hook output"
        );
        assert_eq!(
            reason(
                "git@host: Permission denied (publickey).\nfatal: Could not read from remote repository.\n"
            ),
            Some(GitFailureReason::AuthenticationFailed)
        );
        assert_eq!(
            reason("\u{1b}[31mfatal:\u{1b}[m a branch named 'x' already exists\n"),
            Some(GitFailureReason::BranchAlreadyExists)
        );
        assert_eq!(
            reason("fatal: invalid reference: nope\n"),
            Some(GitFailureReason::RefNotFound)
        );
        assert_eq!(
            reason("error: object 1 is a tree, not a commit\nfatal: invalid reference: nope\n"),
            None
        );
        let rejected = " ! [rejected]        a -> a (non-fast-forward)\n";
        assert_eq!(
            reason(&format!(
                "{rejected}error: failed to push some refs to 'x'\n"
            )),
            Some(GitFailureReason::PushRejectedNonFastForward)
        );
        assert_eq!(reason(rejected), None, "a fetch prints the same line");
        assert_eq!(
            reason("fatal: not a git repository\n"),
            Some(GitFailureReason::NotARepository)
        );
    }

    #[test]
    fn reads_git_versions() {
        assert!(version_at_least("git version 2.45.1.windows.1\n", 45));
        assert!(!version_at_least("git version 2.24.3 (x)\n", 25));
        assert!(version_at_least("git version 3.0.0\n", 45));
    }
}
