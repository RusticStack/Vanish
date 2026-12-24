//! Talking to remotes: adding them, fetching, following remote branches and pulling.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::branches::{BranchOperations, git_dir_args};
use crate::driver::{
    Cmd, DriverError, GitDriver, Result, blocking, canonical, classify_git_failure, failure_detail,
    is_match, pattern, trim_ascii,
};
use crate::error::GitCommandError;
use crate::git::EnvChanges;
use crate::paths;
use crate::refs::{
    branch_name_from_head_ref, parse_remote_names, parse_remote_ref, repository_cwd,
};
use crate::remote_url::normalize_git_remote_url;

const FETCH_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// A fetch that moves less than this many bytes a second for this long is aborted and rerun.
const LOW_SPEED_BYTES_PER_SECOND: &str = "1000";
const LOW_SPEED_SECONDS: &str = "30";
const REMOTE_HEAD_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a background refresh asks a remote for its default branch.
const REMOTE_HEAD_INTERVAL: Duration = Duration::from_secs(5 * 60);
const REMOTE_HEAD_CAPACITY: usize = 2_048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PullStatus {
    Pulled,
    SkippedUpToDate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullResult {
    pub status: PullStatus,
    pub ref_name: String,
    pub upstream_ref: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshBranchInput {
    pub cwd: PathBuf,
    pub target_commit: String,
    /// The branch that must be checked out; any HEAD when `None`.
    #[serde(default)]
    pub branch: Option<String>,
    /// Allows moving off this commit although the target does not contain it.
    #[serde(default)]
    pub reset_when_head_commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshBranchResult {
    pub head_commit: String,
    pub moved: bool,
    pub on_target: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingCommit {
    pub commit_sha: String,
    /// As `<remote>/<branch>`.
    pub remote_ref_name: String,
}

/// The remote branch a new worktree starts from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeBaseRemote {
    pub remote_name: String,
    pub branch_name: String,
}

pattern!(
    AUTHENTICATION_LINE,
    r"(?i)^(?:fatal: (?:Authentication failed|could not read (?:Username|Password))\b|\S+: Permission denied \(publickey)"
);
pattern!(
    UNREACHABLE_LINE,
    r"(?i)^(?:(?:fatal: |ssh: )?Could not resolve host(?:name)?\b|fatal: unable to access .+: (?:Could not resolve host|Failed to connect)\b|ssh: connect to host \S+ port \d+: (?:Connection timed out|Connection refused|Network is unreachable)\b)"
);
pattern!(
    NO_REPOSITORY_LINE,
    r"(?i)^(?:remote: Repository not found\.?$|fatal: repository .+ not found$|fatal: .+ does not appear to be a git repository$)"
);
pattern!(BAD_REF_LINE, r"(?i)^fatal: bad object refs/");
// Git 2.53+ reports ref races as fetching-ref failures; older versions say cannot lock ref.
pattern!(
    REF_LOCK_LINE,
    r#"(?i)^(?:(?:error|fatal): cannot lock ref\b|fatal: Unable to create ['"].+\.lock['"]:|error: fetching ref \S+ failed: (?:incorrect old value provided|reference already exists)$)"#
);
// A stalled or dropped HTTP(S) transfer, not a refused connection or an HTTP status.
pattern!(
    HTTP_TRANSFER_LINE,
    r"(?i)^(?:error: RPC failed; curl \d+ |fatal: unable to access .+: Operation too slow\b)"
);
pattern!(
    UNTRACKABLE_START_POINT,
    r"(?m)^fatal: cannot set up tracking information; starting point '.+' is not a branch$"
);
pattern!(SYMBOLIC_REMOTE_HEAD, r"(?m)^ref: refs/heads/(.+)\tHEAD$");
pattern!(REMOTE_HEAD_ID, r"(?m)^([0-9a-f]+)\tHEAD$");
pattern!(INVALID_BRANCH_CHARS, r"[\x00-\x20\x7f~^:?*\[\\]|\.\.|@\{");

fn any_line(stderr: &str, pattern: &crate::driver::Pattern) -> bool {
    stderr.lines().any(|line| is_match(pattern, line.trim()))
}

/// The sentence for a fetch or pull failure whose cause is recognized.
fn fetch_failure_detail(stderr: &str) -> Option<&'static str> {
    Some(if any_line(stderr, &AUTHENTICATION_LINE) {
        "Git could not authenticate with the remote. Check Git credentials or SSH access on the server, then retry."
    } else if any_line(stderr, &UNREACHABLE_LINE) {
        "Git could not reach the remote. Check the server's network connection and remote host, then retry."
    } else if any_line(stderr, &NO_REPOSITORY_LINE) {
        "Git could not access the remote repository. Check the remote URL and repository permissions on the server."
    } else if any_line(stderr, &REF_LOCK_LINE) {
        "Git could not update a local reference. Another Git operation or a stale lock may be blocking the fetch; check the repository on the server, then retry."
    } else if any_line(stderr, &BAD_REF_LINE) {
        "Git found a broken local ref. Check the local repository on the server for a damaged or stray ref, then retry."
    } else {
        return None;
    })
}

fn sanitize_remote_name(name: &str) -> String {
    let mut sanitized = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            sanitized.push(c);
        } else if !sanitized.ends_with('\u{0}') {
            sanitized.push('\u{0}');
        }
    }
    let sanitized = sanitized.replace('\u{0}', "-");
    let trimmed = sanitized.trim_matches('-');
    if trimmed.is_empty() {
        "fork".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Fetch URLs from `git remote -v`, keeping Git's order.
fn fetch_urls(listing: &str) -> Vec<(&str, &str)> {
    let mut urls: Vec<(&str, &str)> = Vec::new();
    for line in listing.lines() {
        // A tab comes before the URL and one space before the direction; partial clones append
        // the filter, as in "(fetch) [blob:none]".
        let Some((name, rest)) = line.split_once('\t') else {
            continue;
        };
        let rest = match rest.rsplit_once(" [") {
            Some((head, filter))
                if filter.ends_with(']') && !filter[..filter.len() - 1].contains(']') =>
            {
                head.trim_end()
            }
            _ => rest,
        };
        let Some(url) = rest.strip_suffix(" (fetch)") else {
            continue;
        };
        if name.is_empty() || url.is_empty() {
            continue;
        }
        match urls.iter_mut().find(|(existing, _)| *existing == name) {
            Some(entry) => entry.1 = url,
            None => urls.push((name, url)),
        }
    }
    urls
}

/// Removes `index.lock` unless it was moved into place.
struct IndexLock {
    path: PathBuf,
    held: bool,
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        if self.held {
            // Best effort: nothing can be done about a lock that will not delete here.
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Takes `index.lock` with a copy of the index, keeping its times: a fresh mtime would let git
/// trust racily clean entries and overwrite an edit.
fn lock_index(index: &Path, lock: &Path) -> std::io::Result<IndexLock> {
    let mut source = std::fs::File::open(index)?;
    let mut target = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(lock)?;
    let held = IndexLock {
        path: lock.to_path_buf(),
        held: true,
    };
    std::io::copy(&mut source, &mut target)?;
    let metadata = source.metadata()?;
    target.set_times(
        std::fs::FileTimes::new()
            .set_accessed(metadata.accessed()?)
            .set_modified(metadata.modified()?),
    )?;
    Ok(held)
}

impl GitDriver {
    /// The environment that keeps a fetch nobody is watching from prompting for credentials.
    #[must_use]
    pub fn upstream_refresh_env(&self) -> Vec<(OsString, Option<OsString>)> {
        let set = |name: &str, value: OsString| (OsString::from(name), Some(value));
        let preserve = self
            .environment("VANISH_GIT_PRESERVE_ASKPASS")
            .is_some_and(|value| value == "1");
        let askpass = preserve
            .then(|| self.environment("GIT_ASKPASS"))
            .flatten()
            .unwrap_or_default();
        vec![
            set("GCM_INTERACTIVE", "never".into()),
            set("GIT_ASKPASS", askpass),
            set("GIT_TERMINAL_PROMPT", "0".into()),
            set("SSH_ASKPASS", OsString::new()),
            set("SSH_ASKPASS_REQUIRE", "never".into()),
        ]
    }

    /// Held by whoever fetches `remote` of a repository, so a pull and a background fetch do not
    /// contend for the same ref locks.
    #[must_use]
    pub fn fetch_lock(&self, common_dir: &Path, remote: &str) -> Arc<Mutex<()>> {
        self.shared
            .fetch_locks
            .get((common_dir.to_path_buf(), remote.to_owned()))
    }

    /// The name of a remote for `url`, adding one under `preferred_name` if none has it.
    ///
    /// # Errors
    /// If git cannot list or add remotes.
    pub async fn ensure_remote(
        &self,
        cwd: &Path,
        preferred_name: &str,
        url: &str,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let result = self
            .ensure_remote_unchecked(cwd, preferred_name, url, cancel)
            .await;
        self.invalidate_after(cwd).await;
        result
    }

    async fn ensure_remote_unchecked(
        &self,
        cwd: &Path,
        preferred_name: &str,
        url: &str,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let preferred = sanitize_remote_name(preferred_name);
        let target = normalize_git_remote_url(url);
        let list = || {
            let cmd = Cmd::new(
                "GitVcsDriver.ensureRemote.listRemoteUrls",
                cwd,
                ["remote", "-v"],
            );
            self.stdout(cmd, cancel)
        };
        let matching = |urls: &[(&str, &str)]| {
            urls.iter()
                .find(|(_, url)| normalize_git_remote_url(url) == target)
                .map(|(name, _)| (*name).to_owned())
        };
        let listing = list().await?;
        let urls = fetch_urls(&listing);
        if let Some(existing) = matching(&urls) {
            return Ok(existing);
        }
        let mut name = preferred.clone();
        let mut suffix = 1;
        while urls.iter().any(|(existing, _)| *existing == name) {
            name = format!("{preferred}-{suffix}");
            suffix += 1;
        }
        let add = Cmd::new(
            "GitVcsDriver.ensureRemote.add",
            cwd,
            ["remote", "add", "--", &name, url],
        )
        .writes_shared_config();
        match self.exec_retrying_config_lock(add, cancel).await {
            Ok(_) => Ok(name),
            // A parallel launch for the same fork may have added it since the listing above.
            Err(error) => {
                let listing = list().await?;
                matching(&fetch_urls(&listing)).ok_or(error)
            }
        }
    }

    /// Fetches a remote, or just one of its branches. A branch the remote no longer has fetches
    /// everything instead.
    ///
    /// # Errors
    /// If the fetch fails.
    pub async fn fetch_remote(
        &self,
        cwd: &Path,
        remote: &str,
        ref_name: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let result = match self.fetch_remote_ref(cwd, remote, ref_name, cancel).await {
            Ok(false) => self
                .fetch_remote_ref(cwd, remote, None, cancel)
                .await
                .map(drop),
            other => other.map(drop),
        };
        self.invalidate_after(cwd).await;
        result
    }

    /// `false` when the remote has no branch of that name.
    async fn fetch_remote_ref(
        &self,
        cwd: &Path,
        remote: &str,
        ref_name: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let fallback = format!("git fetch {remote} failed");
        let env = self.upstream_refresh_env();
        let branch = ref_name.map(|name| {
            parse_remote_ref(name, &[remote])
                .map_or_else(|| name.to_owned(), |parsed| parsed.branch_name)
        });
        let args = match &branch {
            None => vec![
                "fetch".to_owned(),
                "--quiet".into(),
                "--".into(),
                remote.into(),
            ],
            Some(branch) => vec![
                "fetch".to_owned(),
                "--quiet".into(),
                "--no-tags".into(),
                "--".into(),
                remote.into(),
                format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}"),
            ],
        };
        let cmd = Cmd::new("GitVcsDriver.fetchRemote", cwd, args)
            .envs(&env)
            .timeout(FETCH_TIMEOUT)
            .allow_failure();
        let stall_bounded = cmd
            .clone()
            .config("http.lowSpeedLimit", LOW_SPEED_BYTES_PER_SECOND)
            .config("http.lowSpeedTime", LOW_SPEED_SECONDS);
        let mut output = self.exec(stall_bounded, cancel).await?;
        // A fetch that lost a ref to another fetch or a stalled socket succeeds on a rerun. The
        // low-speed limit also aborts a remote that is slow but alive, so the rerun drops it.
        if output.exit_code != 0
            && (any_line(&output.stderr, &REF_LOCK_LINE)
                || any_line(&output.stderr, &HTTP_TRANSFER_LINE))
        {
            output = self.exec(cmd.clone(), cancel).await?;
        }
        if output.exit_code != 0 {
            if let Some(branch) = &branch {
                let missing = format!("fatal: couldn't find remote ref refs/heads/{branch}");
                if output.stderr.lines().any(|line| line == missing) {
                    return Ok(false);
                }
            }
            let detail = fetch_failure_detail(&output.stderr).map_or(fallback, str::to_owned);
            return Err(cmd.failed(&output, detail).into());
        }
        if branch.is_none()
            && let Ok(common_dir) = self.common_dir(cwd, cancel).await
        {
            self.refresh_remote_head(&common_dir, remote, None, cancel)
                .await;
        }
        Ok(true)
    }

    /// Follows a remote's change of default branch, which fetch never does before Git 2.48.
    /// Passing `background` (extra environment for the connection) throttles it. Errors are
    /// ignored: the old default stays.
    pub async fn refresh_remote_head(
        &self,
        common_dir: &Path,
        remote: &str,
        background: Option<&[(OsString, Option<OsString>)]>,
        cancel: &CancellationToken,
    ) {
        {
            let mut refreshed = self
                .shared
                .remote_head_refreshed
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let key = (common_dir.to_path_buf(), remote.to_owned());
            if background.is_some()
                && refreshed
                    .get(&key)
                    .is_some_and(|at| at.elapsed() < REMOTE_HEAD_INTERVAL)
            {
                return;
            }
            if refreshed.len() >= REMOTE_HEAD_CAPACITY
                && let Some(oldest) = refreshed
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(key, _)| key.clone())
            {
                refreshed.remove(&oldest);
            }
            refreshed.insert(key, Instant::now());
        }
        if let Err(error) = self
            .follow_remote_head(common_dir, remote, background.unwrap_or_default(), cancel)
            .await
        {
            tracing::debug!(%error, "could not follow the remote's default branch");
        }
    }

    async fn follow_remote_head(
        &self,
        common_dir: &Path,
        remote: &str,
        extra_env: &[(OsString, Option<OsString>)],
        cancel: &CancellationToken,
    ) -> Result<()> {
        let cwd = repository_cwd(common_dir);
        let command = |args: &[&str]| {
            let mut all = git_dir_args(Some(common_dir));
            all.extend(args.iter().map(OsString::from));
            Cmd::new("GitVcsDriver.refreshRemoteHead", cwd, all).allow_failure()
        };
        // Git's own opt-outs from moving `<remote>/HEAD` on fetch.
        let follow = format!("remote.{remote}.followRemoteHEAD");
        let follow = self
            .stdout(command(&["config", "--get", &follow]), cancel)
            .await?;
        let follow = trim_ascii(&follow);
        if follow == "never" || follow == "warn" || follow.starts_with("warn-if-not-") {
            return Ok(());
        }
        let before = self
            .default_branch_name_in(cwd, remote, Some(common_dir), cancel)
            .await?;
        // `set-head --auto` rewrites the ref and its reflog even when nothing changed, so ask.
        let mut env: EnvChanges = self.upstream_refresh_env();
        env.extend_from_slice(extra_env);
        let listed = self
            .exec(
                command(&["ls-remote", "--symref", "--", remote, "HEAD"])
                    .envs(&env)
                    .timeout(REMOTE_HEAD_TIMEOUT),
                cancel,
            )
            .await?;
        if listed.exit_code != 0 {
            return Ok(());
        }
        let capture = |pattern: &crate::driver::Pattern| {
            pattern
                .as_ref()
                .and_then(|regex| regex.captures(&listed.stdout))
                .map(|found| found[1].to_owned())
        };
        let remote_default = capture(&SYMBOLIC_REMOTE_HEAD);
        if remote_default == before {
            return Ok(());
        }
        if let Some(remote_default) = remote_default {
            // Fails without writing when the new default has not been fetched yet.
            self.exec(
                command(&["remote", "set-head", "--", remote, &remote_default]),
                cancel,
            )
            .await?;
        } else {
            // Without a symref `set-head --auto` guesses from object ids. Skip it while the
            // current default still points where the remote's HEAD does.
            let Some(head_id) = capture(&REMOTE_HEAD_ID) else {
                return Ok(());
            };
            if before.is_some() {
                let head = format!("refs/remotes/{remote}/HEAD");
                let local = self
                    .exec(
                        command(&["rev-parse", "--verify", "--quiet", &head]),
                        cancel,
                    )
                    .await?;
                if local.exit_code == 0 && trim_ascii(&local.stdout) == head_id {
                    return Ok(());
                }
            }
            self.exec(
                command(&["remote", "set-head", "--auto", "--", remote])
                    .envs(&env)
                    .timeout(REMOTE_HEAD_TIMEOUT),
                cancel,
            )
            .await?;
        }
        if self
            .default_branch_name_in(cwd, remote, Some(common_dir), cancel)
            .await?
            != before
        {
            self.invalidate_snapshots(common_dir);
        }
        Ok(())
    }

    /// Fetches one branch and makes the local branch `local_branch` point at it.
    ///
    /// # Errors
    /// If the fetch or the branch update fails.
    pub async fn fetch_remote_branch(
        &self,
        cwd: &Path,
        remote: &str,
        remote_branch: &str,
        local_branch: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let result = async {
            let target = format!("refs/remotes/{remote}/{remote_branch}");
            let refspec = format!("+refs/heads/{remote_branch}:{target}");
            let fetch = Cmd::new(
                "GitVcsDriver.fetchRemoteBranch.fetch",
                cwd,
                ["fetch", "--quiet", "--no-tags", "--", remote, &refspec],
            );
            self.exec(fetch, cancel).await?;
            if !self.branch_exists(cwd, local_branch, cancel).await? {
                let operations = BranchOperations {
                    create: "GitVcsDriver.fetchRemoteBranch.materialize",
                    resolve: "GitVcsDriver.fetchRemoteBranch.materialize.resolveStartPoint",
                    track: "GitVcsDriver.fetchRemoteBranch.materialize.track",
                };
                return self
                    .create_branch_at(
                        &operations,
                        cwd,
                        local_branch,
                        &target,
                        "git branch create failed",
                        cancel,
                    )
                    .await;
            }
            let force = Cmd::new(
                "GitVcsDriver.fetchRemoteBranch.materialize",
                cwd,
                ["branch", "--force", "--", local_branch, &target],
            )
            .writes_shared_config();
            self.exec(force, cancel).await.map(drop)
        }
        .await;
        self.invalidate_after(cwd).await;
        result
    }

    /// Updates one remote-tracking branch.
    ///
    /// # Errors
    /// If the fetch fails.
    pub async fn fetch_remote_tracking_branch(
        &self,
        cwd: &Path,
        remote: &str,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let refspec = format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}");
        let cmd = Cmd::new(
            "GitVcsDriver.fetchRemoteTrackingBranch",
            cwd,
            ["fetch", "--quiet", "--no-tags", "--", remote, &refspec],
        )
        .timeout(FETCH_TIMEOUT)
        .allow_failure();
        let output = self.exec(cmd.clone(), cancel).await;
        self.invalidate_after(cwd).await;
        let output = output?;
        if output.exit_code == 0 {
            return Ok(());
        }
        let reason = classify_git_failure(&output.stderr);
        let detail = fetch_failure_detail(&output.stderr).unwrap_or_else(|| failure_detail(reason));
        Err(GitCommandError {
            reason,
            ..cmd.failed(&output, detail)
        }
        .into())
    }

    /// Makes a local branch follow a remote branch.
    ///
    /// # Errors
    /// If git cannot record the upstream.
    pub async fn set_branch_upstream(
        &self,
        cwd: &Path,
        branch: &str,
        remote: &str,
        remote_branch: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let result = async {
            // Mapping detection and both writes stay under one lock across sibling worktrees.
            let _lock = self.lock_shared_config(cwd, cancel).await?;
            let upstream = format!("refs/remotes/{remote}/{remote_branch}");
            let set = Cmd::new(
                "GitVcsDriver.setBranchUpstream",
                cwd,
                ["branch", "--set-upstream-to", &upstream, "--", branch],
            );
            let first = self.exec(set.clone().allow_failure(), cancel).await?;
            if first.exit_code == 0 {
                return Ok(());
            }
            // Git wants a fetch mapping even when the tracking ref exists. A glob, because an
            // exact source fails every later fetch once the branch is deleted.
            if is_match(&UNTRACKABLE_START_POINT, &first.stderr) {
                let key = format!("remote.{remote}.fetch");
                let mapping =
                    format!("+refs/heads/{remote_branch}*:refs/remotes/{remote}/{remote_branch}*");
                let add = Cmd::new(
                    "GitVcsDriver.setBranchUpstream.addFetchMapping",
                    cwd,
                    ["config", "--add", &key, &mapping],
                );
                self.exec_retrying_config_lock(add, cancel).await?;
            }
            self.exec_retrying_config_lock(set, cancel).await.map(drop)
        }
        .await;
        self.invalidate_after(cwd).await;
        result
    }

    /// Fetches `ref_name` straight into a local branch.
    ///
    /// # Errors
    /// If there is no remote or the fetch fails.
    pub async fn fetch_ref_into_branch(
        &self,
        cwd: &Path,
        remote: Option<&str>,
        ref_name: &str,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let result = async {
            let remote = match remote {
                Some(remote) => remote.to_owned(),
                None => self.resolve_primary_remote_name(cwd, cancel).await?,
            };
            let refspec = format!("+{ref_name}:refs/heads/{branch}");
            let fetch = Cmd::new(
                "GitVcsDriver.fetchRefIntoBranch",
                cwd,
                ["fetch", "--quiet", "--no-tags", "--", &remote, &refspec],
            )
            .fallback("git fetch ref into branch failed");
            self.exec(fetch, cancel).await.map(drop)
        }
        .await;
        self.invalidate_after(cwd).await;
        result
    }

    /// The commit a remote ref names, fetched without touching any branch.
    ///
    /// # Errors
    /// If there is no remote or the fetch fails.
    pub async fn fetch_ref_commit(
        &self,
        cwd: &Path,
        remote: Option<&str>,
        ref_name: &str,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let remote = match remote {
            Some(remote) => remote.to_owned(),
            None => self.resolve_primary_remote_name(cwd, cancel).await?,
        };
        // A private ref: a branch may be checked out, and any other fetch replaces FETCH_HEAD.
        let fetched = format!("refs/vanish/fetch-ref/{}", uuid::Uuid::new_v4());
        let refspec = format!("+{ref_name}:{fetched}");
        let fetch = Cmd::new(
            "GitVcsDriver.fetchRefCommit",
            cwd,
            [
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-write-fetch-head",
                "--",
                &remote,
                &refspec,
            ],
        )
        .fallback("git fetch ref failed");
        let result = match self.exec(fetch, cancel).await {
            Ok(_) => self.resolve_commit(cwd, &fetched, cancel).await,
            Err(error) => Err(error),
        };
        let drop_ref = Cmd::new(
            "GitVcsDriver.fetchRefCommit.dropRef",
            cwd,
            ["update-ref", "-d", &fetched],
        )
        .allow_failure();
        if let Err(error) = self.exec(drop_ref, &CancellationToken::new()).await {
            tracing::warn!(%error, "could not delete the temporary fetch ref");
        }
        self.invalidate_after(cwd).await;
        result
    }

    /// The commit of a remote-tracking branch; a name without a remote is looked up on
    /// `fallback_remote`.
    ///
    /// # Errors
    /// If there is no such tracking ref.
    pub async fn resolve_remote_tracking_commit(
        &self,
        cwd: &Path,
        ref_name: &str,
        fallback_remote: &str,
        cancel: &CancellationToken,
    ) -> Result<TrackingCommit> {
        let remotes = self.list_remote_names(cwd, cancel).await?;
        let remotes = parse_remote_names(&remotes.join("\n"));
        let remote_ref_name = parse_remote_ref(ref_name, &remotes).map_or_else(
            || format!("{fallback_remote}/{ref_name}"),
            |parsed| parsed.remote_ref,
        );
        let commit = format!("refs/remotes/{remote_ref_name}^{{commit}}");
        let cmd = Cmd::new(
            "GitVcsDriver.resolveRemoteTrackingCommit",
            cwd,
            ["rev-parse", "--verify", &commit],
        );
        let commit_sha = self.stdout(cmd, cancel).await?.trim().to_owned();
        Ok(TrackingCommit {
            commit_sha,
            remote_ref_name,
        })
    }

    /// The remote branch to start a worktree from when asked for `ref_name`.
    ///
    /// # Errors
    /// If git cannot list remotes or refs.
    pub async fn resolve_worktree_base_remote(
        &self,
        cwd: &Path,
        ref_name: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<WorktreeBaseRemote>> {
        let remotes = self.list_remote_names(cwd, cancel).await?;
        let remotes = parse_remote_names(&remotes.join("\n"));
        // Upstream atoms read config even before the tracking ref has been fetched.
        let local = format!("refs/heads/{ref_name}");
        let cmd = Cmd::new(
            "GitVcsDriver.resolveWorktreeBaseRemote",
            cwd,
            [
                "for-each-ref",
                "--format=%(refname)\t%(upstream:remotename)\t%(upstream:remoteref)",
                &local,
            ],
        );
        let listed = self.stdout(cmd, cancel).await?;
        // for-each-ref also returns the ref's descendants, so match it exactly.
        let branch = listed
            .split('\n')
            .map(|line| line.split('\t').collect::<Vec<_>>())
            .find(|fields| fields[0] == local);
        let target = match branch {
            // A remote of "." tracks another local branch; it is not a remote name.
            Some(fields) => {
                let remote = fields.get(1).copied().unwrap_or_default();
                fields
                    .get(2)
                    .and_then(|merge| merge.strip_prefix("refs/heads/"))
                    .filter(|_| remotes.iter().any(|name| name == remote))
                    .map(|branch| (remote.to_owned(), branch.to_owned()))
            }
            None => parse_remote_ref(ref_name, &remotes)
                .map(|parsed| (parsed.remote_name, parsed.branch_name)),
        };
        let (remote_name, branch_name) =
            target.unwrap_or_else(|| ("origin".to_owned(), ref_name.to_owned()));
        // `<remote>/HEAD` is a pointer rather than a branch, and a revision expression is no
        // branch name at all.
        let valid = remotes.contains(&remote_name)
            && branch_name != "HEAD"
            && !branch_name.starts_with('-')
            && !is_match(&INVALID_BRANCH_CHARS, &branch_name);
        Ok(valid.then_some(WorktreeBaseRemote {
            remote_name,
            branch_name,
        }))
    }

    /// Fetches the remote branch a worktree would start from; `None` when there is none.
    ///
    /// # Errors
    /// If the fetch fails.
    pub async fn fetch_worktree_base_commit(
        &self,
        cwd: &Path,
        ref_name: &str,
        remote: Option<WorktreeBaseRemote>,
        cancel: &CancellationToken,
    ) -> Result<Option<TrackingCommit>> {
        let remote = match remote {
            Some(remote) => Some(remote),
            None => {
                self.resolve_worktree_base_remote(cwd, ref_name, cancel)
                    .await?
            }
        };
        let Some(WorktreeBaseRemote {
            remote_name,
            branch_name,
        }) = remote
        else {
            return Ok(None);
        };
        let remote_ref_name = format!("{remote_name}/{branch_name}");
        // A missing remote branch can leave a stale tracking ref; never resolve it.
        let fetched = self
            .fetch_remote_ref(cwd, &remote_name, Some(&remote_ref_name), cancel)
            .await;
        self.invalidate_after(cwd).await;
        if !fetched? {
            return Ok(None);
        }
        let commit = format!("refs/remotes/{remote_ref_name}^{{commit}}");
        let cmd = Cmd::new(
            "GitVcsDriver.fetchWorktreeBaseCommit",
            cwd,
            ["rev-parse", "--verify", "--quiet", &commit],
        )
        .allow_failure();
        let output = self.exec(cmd, cancel).await?;
        Ok((output.exit_code == 0).then(|| TrackingCommit {
            commit_sha: output.stdout.trim().to_owned(),
            remote_ref_name,
        }))
    }

    /// Moves a clean checkout to `target_commit` without ever overwriting an edit.
    ///
    /// # Errors
    /// If another command holds the index or git cannot move the checkout.
    pub async fn refresh_checked_out_branch(
        &self,
        input: &RefreshBranchInput,
        cancel: &CancellationToken,
    ) -> Result<RefreshBranchResult> {
        let result = self.refresh_unchecked(input, cancel).await;
        self.invalidate_after(&input.cwd).await;
        result
    }

    async fn head_ref(&self, cwd: &Path, cancel: &CancellationToken) -> Result<Option<String>> {
        let cmd = Cmd::new(
            "GitVcsDriver.refreshCheckedOutBranch.headRef",
            cwd,
            ["symbolic-ref", "--quiet", "HEAD"],
        )
        .timeout(Duration::from_secs(5))
        .allow_failure();
        let output = self.exec(cmd, cancel).await?;
        Ok((output.exit_code == 0).then(|| output.stdout.trim().to_owned()))
    }

    /// Whether this checkout and its submodules have nothing uncommitted.
    async fn is_clean_for_refresh(&self, cwd: &Path, cancel: &CancellationToken) -> Result<bool> {
        let clean = |args: Vec<String>| {
            let mut all: Vec<String> = [
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.untrackedCache=false",
                "-c",
                "status.showUntrackedFiles=normal",
            ]
            .map(str::to_owned)
            .to_vec();
            all.extend(args);
            // One byte of output is enough to know it is dirty.
            let cmd = Cmd::new("GitVcsDriver.refreshCheckedOutBranch.status", cwd, all)
                .max_output(1)
                .truncate();
            async move {
                match self.exec(cmd, cancel).await {
                    Ok(output) => Ok(output.stdout.is_empty() && !output.stdout_truncated),
                    Err(DriverError::Cancelled) => Err(DriverError::Cancelled),
                    Err(_) => Ok(false),
                }
            }
        };
        // Each parent checks gitlinks. Every populated submodule is checked too, because the
        // parent's --ignore-submodules does not reach nested ones.
        let submodules = self.has_gitmodules(cwd, cancel).await?;
        let ignore = if submodules {
            "--ignore-submodules=dirty"
        } else {
            "--ignore-submodules=none"
        };
        let status = ["status", "--porcelain", ignore];
        if !clean(status.map(str::to_owned).to_vec()).await? {
            return Ok(false);
        }
        if !submodules {
            return Ok(true);
        }
        let each = format!("git {}", status.join(" "));
        clean(
            ["submodule", "foreach", "--quiet", "--recursive", &each]
                .map(str::to_owned)
                .to_vec(),
        )
        .await
    }

    async fn refresh_unchecked(
        &self,
        input: &RefreshBranchInput,
        cancel: &CancellationToken,
    ) -> Result<RefreshBranchResult> {
        let cwd = input.cwd.as_path();
        let target = input.target_commit.as_str();
        let head = self.resolve_commit(cwd, "HEAD", cancel).await?;
        let stay = |head_commit: String, on_target: bool| {
            Ok(RefreshBranchResult {
                head_commit,
                moved: false,
                on_target,
            })
        };
        let branch_ref = input.branch.as_ref().map(|b| format!("refs/heads/{b}"));
        if head == target {
            let Some(branch_ref) = &branch_ref else {
                return stay(head, true);
            };
            // Another branch can sit at the same commit, and a switch can land between reads.
            let expected = Some(branch_ref);
            let on_target = self.head_ref(cwd, cancel).await?.as_ref() == expected
                && self.resolve_commit(cwd, branch_ref, cancel).await? == target
                && self.head_ref(cwd, cancel).await?.as_ref() == expected;
            return stay(head, on_target);
        }
        if !self.is_clean_for_refresh(cwd, cancel).await? {
            return stay(head, false);
        }
        let ancestor = Cmd::new(
            "GitVcsDriver.refreshCheckedOutBranch.isAncestor",
            cwd,
            ["merge-base", "--is-ancestor", &head, target],
        );
        let ancestor = self.succeeds(ancestor, cancel).await?;
        // A rewritten head needs a reset, allowed only from the commit fetched before.
        if !ancestor && input.reset_when_head_commit.as_deref() != Some(head.as_str()) {
            return stay(head, false);
        }

        let lock_error = || GitCommandError {
            command: "lock index".to_owned(),
            ..GitCommandError::new(
                "GitVcsDriver.refreshCheckedOutBranch.lockIndex",
                cwd,
                "Git index is locked by another command.",
            )
        };
        // Git's relative paths use the physical cwd, even when the project uses a symlink.
        let physical = canonical(cwd).await.ok_or_else(lock_error)?;
        let index_path = Cmd::new(
            "GitVcsDriver.refreshCheckedOutBranch.indexPath",
            cwd,
            ["rev-parse", "--git-path", "index"],
        );
        let index_path = self.stdout(index_path, cancel).await?;
        let index = paths::resolve(&physical, index_path.trim());
        let mut lock_path = index.clone().into_os_string();
        lock_path.push(".lock");
        let lock_path = PathBuf::from(lock_path);
        // Holding index.lock keeps switch, merge and reset from starting, so HEAD names the same
        // branch from the check below until the index is committed.
        let mut lock = {
            let (index, lock_path) = (index.clone(), lock_path.clone());
            blocking(move || lock_index(&index, &lock_path))
                .await?
                .map_err(|_| lock_error())?
        };
        let head_ref = self.head_ref(cwd, cancel).await?;
        let locked_head = self.resolve_commit(cwd, "HEAD", cancel).await?;
        if locked_head != head || (branch_ref.is_some() && head_ref != branch_ref) {
            return stay(locked_head, false);
        }
        if !ancestor {
            // Keep the commit reset away from: a rewritten remote has no path back to it.
            let keep = Cmd::new(
                "GitVcsDriver.refreshCheckedOutBranch.keepPrevious",
                cwd,
                ["update-ref", "refs/vanish/pre-refresh", &head],
            )
            .fallback("git failed to record the previous checkout commit");
            self.exec(keep, cancel).await?;
        }

        // From here on a cancelled caller must not leave files, branch and index apart.
        let uncancellable = CancellationToken::new();
        let read_tree = |from: &str, to: &str| {
            // A two-way merge refuses to overwrite edits racing the cleanliness check.
            Cmd::new(
                "GitVcsDriver.refreshCheckedOutBranch.move",
                cwd,
                ["read-tree", "-m", "-u", from, to],
            )
            .env("GIT_INDEX_FILE", &lock_path)
            .no_timeout()
            .fallback("git failed to move the checkout onto the pull request head")
        };
        self.exec(read_tree(&head, target), &uncancellable).await?;
        let message = format!("refresh: moving to {target}");
        let mut args = vec!["update-ref", "-m", &message];
        match &head_ref {
            Some(head_ref) => args.push(head_ref),
            None => args.extend(["--no-deref", "HEAD"]),
        }
        args.extend([target, &head]);
        let move_ref = Cmd::new("GitVcsDriver.refreshCheckedOutBranch.moveRef", cwd, args)
            .fallback("git failed to move the branch onto the pull request head");
        if let Err(error) = self.exec(move_ref, &uncancellable).await {
            if let Err(undo) = self.exec(read_tree(target, &head), &uncancellable).await {
                tracing::warn!(%undo, "could not put the checkout back");
            }
            return Err(error);
        }
        tokio::fs::rename(&lock_path, &index)
            .await
            .map_err(|_| lock_error())?;
        lock.held = false;
        Ok(RefreshBranchResult {
            head_commit: target.to_owned(),
            moved: true,
            on_target: true,
        })
    }

    /// Fast-forwards the current branch to its upstream.
    ///
    /// # Errors
    /// If HEAD is detached, the branch has no upstream, or git cannot fast-forward.
    pub async fn pull_current_branch(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<PullResult> {
        let result = async {
            let _lock = match self.repository_paths(cwd, false, cancel).await {
                Ok(Some(paths)) => Some(
                    self.shared
                        .pull_locks
                        .lock(paths.common_dir, cancel)
                        .await?,
                ),
                Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
                Ok(None) | Err(_) => None,
            };
            self.pull_unlocked(cwd, cancel).await
        }
        .await;
        self.invalidate_after(cwd).await;
        result
    }

    async fn upstream_name(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let spec = "@{upstream}";
        let cmd = Cmd::new(
            "GitVcsDriver.resolveCurrentUpstream",
            cwd,
            ["rev-parse", "--symbolic-full-name", spec],
        )
        .allow_failure();
        let stdout = self.stdout(cmd, cancel).await?;
        let full = trim_ascii(&stdout);
        let name = full
            .strip_prefix("refs/remotes/")
            .or_else(|| full.strip_prefix("refs/heads/"))
            .unwrap_or(full);
        Ok((!name.is_empty() && name != spec).then(|| name.to_owned()))
    }

    async fn head_commit(
        &self,
        operation: &'static str,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let cmd = Cmd::new(operation, cwd, ["rev-parse", "HEAD"]).allow_failure();
        Ok(self.stdout(cmd, cancel).await?.trim().to_owned())
    }

    async fn pull_unlocked(&self, cwd: &Path, cancel: &CancellationToken) -> Result<PullResult> {
        let (ref_name, upstream) = tokio::try_join!(
            self.current_branch("GitVcsDriver.pullCurrentBranch.branch", cwd, cancel),
            self.upstream_name(cwd, cancel),
        )?;
        let mut upstream = upstream;
        // `@{upstream}` needs the tracking ref, which `git pull` fetches when it is missing.
        if upstream.is_none()
            && let Some(branch) = &ref_name
        {
            let remote = self
                .read_config_value(cwd, &format!("branch.{branch}.remote"), cancel)
                .await?;
            let merge = self
                .read_config_value(cwd, &format!("branch.{branch}.merge"), cancel)
                .await?;
            let merge = merge
                .as_deref()
                .map(|merge| merge.strip_prefix("refs/heads/").unwrap_or(merge))
                .filter(|merge| !merge.is_empty());
            if let (Some(remote), Some(merge)) = (remote, merge) {
                upstream = Some(if remote == "." {
                    merge.to_owned()
                } else {
                    format!("{remote}/{merge}")
                });
            }
        }
        let refusal = |detail: &str| {
            Cmd::new("GitVcsDriver.pullCurrentBranch", cwd, ["pull", "--ff-only"]).error(detail)
        };
        let Some(ref_name) = ref_name else {
            return Err(refusal("Cannot pull from detached HEAD.").into());
        };
        let Some(upstream) = upstream else {
            return Err(refusal(
                "Current branch has no upstream configured. Push with upstream first.",
            )
            .into());
        };
        let remote_key = format!("branch.{ref_name}.remote");
        let _fetching = match self.read_config_value(cwd, &remote_key, cancel).await? {
            Some(remote) => {
                let lock = self.fetch_lock(&self.common_dir(cwd, cancel).await?, &remote);
                Some(tokio::select! {
                    () = cancel.cancelled() => return Err(DriverError::Cancelled),
                    guard = lock.lock_owned() => guard,
                })
            }
            None => None,
        };
        let before = self
            .head_commit("GitVcsDriver.pullCurrentBranch.beforeSha", cwd, cancel)
            .await?;
        // HEAD before and after decides the result, so output past the limit is dropped. A
        // deadline would kill git mid-checkout and strand a half-updated tree.
        let pull = |args: &[&str]| {
            Cmd::new("GitVcsDriver.pullCurrentBranch.pull", cwd, args)
                .no_timeout()
                .truncate()
                .allow_failure()
        };
        let mut cmd = pull(&["pull", "--ff-only"]);
        let mut output = self.exec(cmd.clone(), cancel).await?;
        if output.exit_code != 0 && any_line(&output.stderr, &REF_LOCK_LINE) {
            let remote = self.read_config_value(cwd, &remote_key, cancel).await?;
            let merges = Cmd::new(
                "GitVcsDriver.pullCurrentBranch.mergeRefs",
                cwd,
                ["config", "--get-all", &format!("branch.{ref_name}.merge")],
            )
            .allow_failure();
            let merges = self.stdout(merges, cancel).await?;
            let mut merges = trim_ascii(&merges).split('\n').filter(|m| !m.is_empty());
            let head = Cmd::new(
                "GitVcsDriver.pullCurrentBranch.currentBranch",
                cwd,
                ["symbolic-ref", "--quiet", "HEAD"],
            )
            .allow_failure();
            let current = branch_name_from_head_ref(&self.stdout(head, cancel).await?);
            let now = Cmd::new(
                "GitVcsDriver.pullCurrentBranch.currentSha",
                cwd,
                ["rev-parse", "HEAD"],
            );
            let now = self.stdout(now, cancel).await?;
            // A full fetch can fail on an unrelated branch's lock. Retry only the configured
            // upstream, and only while the checkout has not moved.
            if let (Some(remote), Some(merge), None) = (remote, merges.next(), merges.next())
                && current.as_ref() == Some(&ref_name)
                && now.trim() == before
            {
                cmd = pull(&["pull", "--ff-only", "--", &remote, merge]);
                output = self.exec(cmd.clone(), cancel).await?;
            }
        }
        if output.exit_code != 0 {
            let error = GitCommandError {
                reason: classify_git_failure(&output.stderr),
                ..cmd.failed(
                    &output,
                    fetch_failure_detail(&output.stderr).unwrap_or("git pull failed"),
                )
            };
            return Err(error.into());
        }
        let after = self
            .head_commit("GitVcsDriver.pullCurrentBranch.afterSha", cwd, cancel)
            .await?;
        Ok(PullResult {
            status: if !before.is_empty() && before == after {
                PullStatus::SkippedUpToDate
            } else {
                PullStatus::Pulled
            },
            ref_name,
            upstream_ref: Some(upstream),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_remote_names() {
        assert_eq!(sanitize_remote_name("  octo cat/fork!! "), "octo-cat-fork");
        assert_eq!(sanitize_remote_name("a-_.b"), "a-_.b");
        assert_eq!(sanitize_remote_name("///"), "fork");
    }

    #[test]
    fn reads_fetch_urls_of_partial_clones() {
        let listing = "origin\t/a b (fetch) [blob:none]\norigin\t/a b (push)\nup\tx (fetch)\n";
        assert_eq!(fetch_urls(listing), [("origin", "/a b"), ("up", "x")]);
    }
}
