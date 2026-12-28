//! Status of a checkout: its changes, how its branch stands against its upstream, and the
//! background fetch that keeps that answer current.
#![expect(
    clippy::result_large_err,
    reason = "the errors are the crate's wire type, and every one of them ends a git call"
)]

mod base;
mod cache;
pub(crate) mod exec;
mod local;
mod poll;
mod porcelain;
pub(crate) use porcelain::record_path;
mod remote;
mod totals;
mod types;
mod upstream;
mod workflow;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

use crate::error::GitCommandError;
use crate::git::Git;
use crate::paths;

pub use poll::PollStatus;
pub use types::*;
pub use workflow::{
    AutoPull, ChangeRequestLookup, Divergence, FoundChangeRequest, RemoteStatusOptions,
    StatusError, StatusHost, StatusWorkflow, auto_pull_blocker,
};

pub(crate) use cache::{Bounded, Cache, lock};
use exec::{Call, trim_ascii};

const CACHE_CAPACITY: usize = 2_048;
const LAYOUT_TTL: Duration = Duration::from_secs(10 * 60);
const NON_REPOSITORY_LAYOUT_TTL: Duration = Duration::from_secs(1);
const DEFAULT_BRANCH_TTL: Duration = Duration::from_secs(5 * 60);
const REMOTE_EXISTS_TTL: Duration = Duration::from_secs(5 * 60);
const REFS_GENERATIONS_CAPACITY: usize = 64;

/// Counts the times each repository's refs were seen to move, so cached ref lists and the clients
/// showing them know to read again.
#[derive(Debug, Clone)]
pub struct RefsGenerations(Arc<Mutex<(u64, Bounded<PathBuf, u64>)>>);

impl Default for RefsGenerations {
    fn default() -> Self {
        Self(Arc::new(Mutex::new((
            0,
            Bounded::new(REFS_GENERATIONS_CAPACITY),
        ))))
    }
}

impl RefsGenerations {
    #[must_use]
    pub fn current(&self, common_dir: &Path) -> u64 {
        let mut state = lock(&self.0);
        let (sequence, known) = &mut *state;
        if let Some(generation) = known.get(common_dir) {
            return *generation;
        }
        *sequence += 1;
        known.insert(common_dir.to_path_buf(), *sequence);
        *sequence
    }

    pub fn bump(&self, common_dir: &Path) -> u64 {
        let mut state = lock(&self.0);
        let (sequence, known) = &mut *state;
        *sequence += 1;
        known.insert(common_dir.to_path_buf(), *sequence);
        *sequence
    }
}

/// Where a checkout keeps its repository.
#[derive(Debug)]
struct Layout {
    common_dir: PathBuf,
    worktree_root: Option<PathBuf>,
}

/// The server's setting for how often to fetch; zero turns background fetches off.
pub type FetchInterval = Box<dyn Fn() -> Duration + Send + Sync>;

struct Inner {
    git: Git,
    fetch_interval: FetchInterval,
    refs: RefsGenerations,
    layouts: Cache<PathBuf, Option<Arc<Layout>>>,
    default_branches: Cache<PathBuf, Option<String>>,
    remote_exists: Cache<PathBuf, bool>,
    base: base::State,
    local: local::State,
    totals: totals::State,
    upstream: upstream::State,
    poll: poll::State,
    version: OnceCell<String>,
    /// Ends the background fetches and repacks.
    shutdown: CancellationToken,
}

/// Reads status and keeps the caches it needs. Clones share them.
#[derive(Clone)]
pub struct Status {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Status").finish_non_exhaustive()
    }
}

impl Status {
    #[must_use]
    pub fn new(git: Git, fetch_interval: FetchInterval) -> Self {
        Self {
            inner: Arc::new(Inner {
                git,
                fetch_interval,
                refs: RefsGenerations::default(),
                layouts: Cache::new(CACHE_CAPACITY),
                default_branches: Cache::new(CACHE_CAPACITY),
                remote_exists: Cache::new(CACHE_CAPACITY),
                base: base::State::new(),
                local: local::State::new(),
                totals: totals::State::new(),
                upstream: upstream::State::new(),
                poll: poll::State::new(),
                version: OnceCell::new(),
                shutdown: CancellationToken::new(),
            }),
        }
    }

    /// How often status fetches upstreams; zero when it does not.
    #[must_use]
    pub fn fetch_interval(&self) -> Duration {
        (self.inner.fetch_interval)()
    }

    #[must_use]
    pub fn refs_generations(&self) -> &RefsGenerations {
        &self.inner.refs
    }

    /// Stops background fetches and repacks; their directories are removed as they end.
    pub fn shutdown(&self) {
        self.inner.shutdown.cancel();
    }

    fn git(&self) -> &Git {
        &self.inner.git
    }

    async fn git_at_least(&self, cwd: &Path, minor: u32, cancel: &CancellationToken) -> bool {
        let version = self
            .inner
            .version
            .get_or_try_init(|| {
                Call::new("GitVcsDriver.version", cwd, ["version"]).stdout(self.git(), cancel)
            })
            .await;
        version.is_ok_and(|output| version_at_least(output, minor))
    }

    /// The layout of the repository `cwd` is in, `None` outside one.
    async fn layout(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<Arc<Layout>>, GitCommandError> {
        let key = cache_path(cwd);
        self.inner
            .layouts
            .get_or_load(&key, layout_lifetime, self.read_layout(&key, cancel))
            .await
    }

    async fn read_layout(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<Arc<Layout>>, GitCommandError> {
        let output = Call::new(
            "GitVcsDriver.resolveRepositoryPaths.layout",
            cwd,
            [
                "rev-parse",
                "--git-common-dir",
                "--show-toplevel",
                "--absolute-git-dir",
            ],
        )
        .allow_failure()
        .run(self.git(), cancel)
        .await?;
        // --show-toplevel fails outside a work tree (a bare repository), and a newline in any
        // path splits the output further; both fall back to separate reads.
        let fields: Vec<&str> = crate::git::chomp(&output.stdout).split('\n').collect();
        let combined = match fields.as_slice() {
            [common, root, _] if output.exit_code == 0 && fields.iter().all(|f| !f.is_empty()) => {
                Some((*common, *root))
            }
            _ => None,
        };
        let common_output = match combined {
            Some((common, _)) => common.to_owned(),
            None => {
                let call = Call::new(
                    "GitVcsDriver.resolveRepositoryPaths.commonDir",
                    cwd,
                    ["rev-parse", "--git-common-dir"],
                )
                .allow_failure();
                let mut failure = call.error("Failed to resolve the Git common directory.");
                let result = call.run(self.git(), cancel).await?;
                if result.exit_code != 0 {
                    if exec::is_non_repository_stderr(&result.stderr) {
                        return Ok(None);
                    }
                    failure.exit_code = Some(result.exit_code);
                    failure.stdout_length = Some(exec::utf16_len(&result.stdout));
                    failure.stderr_length = Some(exec::utf16_len(&result.stderr));
                    return Err(failure);
                }
                crate::git::chomp(&result.stdout).to_owned()
            }
        };
        // Git reports relative paths from the physical cwd, which can differ from a symlink.
        let physical = paths::real_path(cwd).await;
        let common_dir = paths::real_path(paths::resolve(&physical, &common_output)).await;
        let worktree_root = match combined {
            Some((_, root)) => Some(paths::resolve(cwd, root)),
            None if output.exit_code == 0 => {
                let result = Call::new(
                    "GitVcsDriver.resolveRepositoryPaths.worktreeRoot",
                    cwd,
                    ["rev-parse", "--show-toplevel"],
                )
                .allow_failure()
                .run(self.git(), cancel)
                .await?;
                // Whitespace before the final newline belongs to the path.
                let root = crate::git::chomp(&result.stdout);
                (result.exit_code == 0 && !root.is_empty()).then(|| paths::resolve(cwd, root))
            }
            None => None,
        };
        Ok(Some(Arc::new(Layout {
            common_dir,
            worktree_root,
        })))
    }

    /// The repository's common git directory.
    async fn common_dir(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<PathBuf, GitCommandError> {
        match self.layout(cwd, cancel).await? {
            Some(layout) => Ok(layout.common_dir.clone()),
            None => Err(Call::new(
                "GitVcsDriver.resolveGitCommonDir",
                cwd,
                ["rev-parse", "--git-common-dir"],
            )
            .error("Cannot resolve a Git common directory outside a repository.")),
        }
    }

    /// The branch `refs/remotes/<remote>/HEAD` names, when it still exists.
    async fn resolve_default_branch(
        &self,
        cwd: &Path,
        remote: &str,
        git_dir_args: &[String],
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        let head = format!("refs/remotes/{remote}/HEAD");
        // Unlike `symbolic-ref`, this fails when the remote deleted the branch HEAD points at.
        let args = git_dir_args.iter().map(String::as_str).chain([
            "rev-parse",
            "--verify",
            "--quiet",
            "--symbolic-full-name",
            &head,
        ]);
        let output = Call::new("GitVcsDriver.resolveDefaultBranchName", cwd, args)
            .allow_failure()
            .run(self.git(), cancel)
            .await?;
        Ok((output.exit_code == 0)
            .then(|| parse_remote_head(&output.stdout, remote))
            .flatten())
    }

    async fn remote_names(
        &self,
        cwd: &Path,
        git_dir_args: &[String],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitCommandError> {
        let args = git_dir_args.iter().map(String::as_str).chain(["remote"]);
        let output = Call::new("GitVcsDriver.listRemoteNames", cwd, args)
            .stdout(self.git(), cancel)
            .await?;
        Ok(output
            .split('\n')
            .map(trim_ascii)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// The default branch of `origin`, or of the first remote when there is no `origin`.
    /// `origin_default` is `origin`'s answer when the caller has just read it.
    async fn primary_default_branch(
        &self,
        cwd: &Path,
        git_dir_args: &[String],
        origin_default: Option<Option<String>>,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        let origin_default = match origin_default {
            Some(known) => known,
            None => {
                self.resolve_default_branch(cwd, "origin", git_dir_args, cancel)
                    .await?
            }
        };
        if origin_default.is_some() {
            return Ok(origin_default);
        }
        let names = self.remote_names(cwd, git_dir_args, cancel).await?;
        match names.first() {
            Some(first) if !names.iter().any(|name| name == "origin") => {
                self.resolve_default_branch(cwd, first, git_dir_args, cancel)
                    .await
            }
            _ => Ok(None),
        }
    }

    async fn cached_default_branch(
        &self,
        common_dir: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        let cwd = checkout_of(common_dir);
        let git_dir_args = git_dir_args(common_dir);
        self.inner
            .default_branches
            .get_or_load(
                &common_dir.to_path_buf(),
                |_| DEFAULT_BRANCH_TTL,
                self.primary_default_branch(cwd, &git_dir_args, None, cancel),
            )
            .await
    }

    async fn cached_remote_exists(
        &self,
        common_dir: &Path,
        cancel: &CancellationToken,
    ) -> Result<bool, GitCommandError> {
        let mut args = git_dir_args(common_dir);
        args.push("remote".to_owned());
        let load = async {
            let output = Call::new(
                "GitVcsDriver.statusDetails.primaryRemoteExists",
                checkout_of(common_dir),
                &args,
            )
            .allow_failure()
            .run(self.git(), cancel)
            .await?;
            Ok(output.exit_code == 0 && !output.stdout.is_empty())
        };
        // A remote added outside the server must show on the next read, so only a hit is kept.
        let lifetime = |exists: &bool| {
            if *exists {
                REMOTE_EXISTS_TTL
            } else {
                Duration::ZERO
            }
        };
        self.inner
            .remote_exists
            .get_or_load(&common_dir.to_path_buf(), lifetime, load)
            .await
    }

    async fn has_any_remote(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<bool, GitCommandError> {
        match self.layout(cwd, cancel).await.ok().flatten() {
            Some(layout) => self.cached_remote_exists(&layout.common_dir, cancel).await,
            None => Ok(!self.remote_names(cwd, &[], cancel).await?.is_empty()),
        }
    }

    /// Reuse the config already available on the status path in the ordinary case.
    async fn selected_primary(
        &self,
        cwd: &Path,
        config: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        if config.is_some_and(|config| !crate::homes::has_choice(config)) {
            return Ok(None);
        }
        crate::homes::explicit_primary(self.git(), cwd, cancel).await
    }

    /// The chosen primary, or the ordinary Git default.
    async fn primary_remote(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        if let Some(selected) = self.selected_primary(cwd, None, cancel).await? {
            return Ok(Some(selected));
        }
        self.implicit_primary(cwd, cancel).await
    }

    async fn implicit_primary(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        if !self.has_any_remote(cwd, cancel).await? {
            return Ok(None);
        }
        let names = self.remote_names(cwd, &[], cancel).await?;
        Ok(crate::homes::default_remote(names.iter().map(String::as_str)).map(str::to_owned))
    }

    /// Forgets the default branch and remotes of the repository `cwd` is in.
    pub async fn invalidate_repository(&self, cwd: &Path, cancel: &CancellationToken) {
        let common = match Call::new(
            "GitVcsDriver.resolveRepositoryPaths.commonDir",
            cwd,
            ["rev-parse", "--git-common-dir"],
        )
        .allow_failure()
        .run(self.git(), cancel)
        .await
        {
            Ok(output) if output.exit_code == 0 => {
                let physical = paths::real_path(cwd).await;
                let out = crate::git::chomp(&output.stdout);
                Some(paths::real_path(paths::resolve(&physical, out)).await)
            }
            _ => None,
        };
        self.inner.layouts.invalidate(&cache_path(cwd));
        let key = common.unwrap_or_else(|| cache_path(cwd));
        self.inner.default_branches.invalidate(&key);
        self.inner.remote_exists.invalidate(&key);
    }
}

fn layout_lifetime(layout: &Option<Arc<Layout>>) -> Duration {
    if layout.is_some() {
        LAYOUT_TTL
    } else {
        NON_REPOSITORY_LAYOUT_TTL
    }
}

/// The key of a directory in the caches.
fn cache_path(cwd: &Path) -> PathBuf {
    let absolute = std::path::absolute(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    paths::resolve(&absolute, ".")
}

/// The folder to run git in for a common git directory.
fn checkout_of(common_dir: &Path) -> &Path {
    match common_dir.parent() {
        Some(parent) if common_dir.file_name().is_some_and(|name| name == ".git") => parent,
        _ => common_dir,
    }
}

fn git_dir_args(common_dir: &Path) -> Vec<String> {
    vec![
        "--git-dir".to_owned(),
        common_dir.to_string_lossy().into_owned(),
    ]
}

fn parse_remote_head(output: &str, remote: &str) -> Option<String> {
    let name = trim_ascii(output).strip_prefix(&format!("refs/remotes/{remote}/"))?;
    (!name.is_empty() && name != "HEAD").then(|| name.to_owned())
}

fn branch_of_head_ref(value: &str) -> Option<String> {
    trim_ascii(value)
        .strip_prefix("refs/heads/")
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn version_at_least(output: &str, minor: u32) -> bool {
    let Some(rest) = output.strip_prefix("git version ") else {
        return false;
    };
    let mut numbers = rest.split(|c: char| !c.is_ascii_digit());
    let mut next = || numbers.next().and_then(|n| n.parse::<u32>().ok());
    match (next(), next()) {
        (Some(major), Some(found)) => major > 2 || (major == 2 && found >= minor),
        _ => false,
    }
}

fn is_oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Every spelling under which the process holds a variable, `name` included. Windows treats
/// them as one, so overriding only some of them would leave another in charge.
fn environment_keys(name: &str) -> Vec<OsString> {
    let mut keys: Vec<OsString> = if cfg!(windows) {
        std::env::vars_os()
            .map(|(key, _)| key)
            .filter(|key| key.eq_ignore_ascii_case(name) && key != name)
            .collect()
    } else {
        Vec::new()
    };
    keys.sort();
    keys.push(name.into());
    keys
}
