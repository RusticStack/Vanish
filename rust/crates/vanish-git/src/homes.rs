//! The user's choice of remote belongs to the clone, including its linked worktrees.
//! Read it on demand. A missing selected remote must never mean "try origin".
#![expect(clippy::result_large_err, reason = "Git's wire error")]

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tokio_util::sync::CancellationToken;

use crate::driver::Cmd;
use crate::status::exec::Call;
use crate::{DriverError, Git, GitCommandError, GitDriver};

pub use crate::remote_url::{display_url, host};

const PRIMARY: &str = "vanish.primaryRemote";
const MIRROR: &str = "vanish.mirrorRemote";
const READ: &str = "GitVcsDriver.readHomes";
const WRITE: &str = "GitVcsDriver.setHomes";

/// Arguments for the workspace's synchronous Git runner, shared with [`explicit_primary`].
pub const EXPLICIT_CONFIG_ARGS: [&str; 5] = [
    "config",
    "--local",
    "--null",
    "--get-regexp",
    r"^(vanish\.(primaryremote|mirrorremote)|remote\..+\.url)$",
];

/// A GitHub host by its name alone.
#[must_use]
pub fn is_github_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let name = host.split(':').next().unwrap_or_default();
    name == "github.com" || name.ends_with(".ghe.com") || name.split('.').any(|l| l == "github")
}

/// A name as Git knows it and a safe display address, if the remote has a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub host: Option<String>,
    pub url: Option<String>,
}

/// The configured choices, even when a remote was removed and the user must choose again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Homes {
    pub primary: Option<String>,
    pub mirror: Option<String>,
    pub remotes: Vec<Remote>,
}

impl Homes {
    #[must_use]
    pub fn remote(&self, name: &str) -> Option<&Remote> {
        self.remotes.iter().find(|r| r.name == name)
    }

    /// The chosen remote, otherwise origin or the first in Git order.
    #[must_use]
    pub fn primary_name(&self) -> Option<&str> {
        if let Some(name) = self.primary.as_deref() {
            if self
                .mirror
                .as_deref()
                .is_some_and(|mirror| mirror == name || self.remote(mirror).is_none())
            {
                return None;
            }
            return self.remote(name).map(|r| r.name.as_str());
        }
        if self.mirror.is_some() {
            return None;
        }
        default_remote(self.remotes.iter().map(|r| r.name.as_str()))
    }
}

/// Modification time and length of the clone's shared config, for checking a
/// cached answer on demand even when the refs did not move.
pub async fn config_stamp(common: &Path) -> Option<(SystemTime, u64)> {
    let metadata = tokio::fs::metadata(common.join("config")).await.ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// The shared config stamp for an ordinary checkout or a linked worktree.
pub async fn checkout_config_stamp(git: &GitDriver, cwd: &Path) -> Option<(SystemTime, u64)> {
    let common = git.common_dir(cwd, &CancellationToken::new()).await.ok()?;
    config_stamp(&common).await
}

/// The checkout root and, when cacheable, a revision for optional turn instructions.
/// Configs can contain credentials. Hash instead of keeping them, even for same-size rewrites
/// in a single filesystem tick.
pub async fn checkout_config_revision(
    git: &GitDriver,
    cwd: &Path,
) -> Option<(PathBuf, Option<u64>)> {
    use std::io::Read as _;

    let paths = git
        .checkout_repository_paths(cwd, false, &CancellationToken::new())
        .await
        .ok()??;
    let root = paths.worktree_root.unwrap_or_else(|| cwd.to_path_buf());
    let revision = crate::driver::blocking(move || {
        let mut revision = DefaultHasher::new();
        let private = paths.git_dir.as_deref().unwrap_or(&paths.common_dir);
        for (path, optional) in [
            (paths.common_dir.join("config"), false),
            (private.join("config.worktree"), true),
            (private.join("HEAD"), false),
        ] {
            path.hash(&mut revision);
            let metadata = match std::fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if optional && error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            };
            const LIMIT: u64 = 1 << 20;
            if !metadata.is_file() || metadata.len() > LIMIT {
                return None;
            }
            let mut data = Vec::new();
            std::fs::File::open(path)
                .ok()?
                .take(LIMIT + 1)
                .read_to_end(&mut data)
                .ok()?;
            if data.len() as u64 > LIMIT {
                return None;
            }
            data.hash(&mut revision);
        }
        Some(revision.finish())
    })
    .await
    .ok()?;
    Some((root, revision))
}

pub(crate) fn default_remote<'a>(mut names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let first = names.next()?;
    Some(if first == "origin" || names.any(|name| name == "origin") {
        "origin"
    } else {
        first
    })
}

fn invalid(cwd: &Path) -> GitCommandError {
    GitCommandError::new(
        READ,
        cwd,
        "Choose an existing primary Git remote and, optionally, a different mirror in this clone.",
    )
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '/'])
        && !name.ends_with(['/', '.'])
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains("//")
        && !name.contains([':', '?', '*', '[', '~', '^', '\\', '\u{fffd}'])
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Keep a broken selection distinguishable from an unset one, but do not expose
/// a URL pasted in place of a name to the UI or to diagnostics.
fn note_choice(slot: &mut Option<String>, value: &str) {
    let name = if slot.is_none() && valid_name(value) {
        value
    } else {
        ""
    };
    *slot = Some(name.to_owned());
}

impl Homes {
    fn validate(&self, cwd: &Path, names: &[&str]) -> Result<(), GitCommandError> {
        if self.mirror.is_some() && (self.primary.is_none() || self.primary == self.mirror)
            || self
                .primary
                .iter()
                .chain(&self.mirror)
                .any(|name| !valid_name(name) || !names.contains(&name.as_str()))
        {
            return Err(invalid(cwd));
        }
        Ok(())
    }
}

/// A full config listing already read by status usually rules out an explicit choice.
/// Never use a global or worktree-only key as the clone's selection.
pub(crate) fn has_choice(config: &str) -> bool {
    config.split_terminator('\0').any(|entry| {
        let key = entry.split_once('\n').map_or(entry, |(key, _)| key);
        matches!(key, "vanish.primaryremote" | "vanish.mirrorremote")
    })
}

async fn choices(
    git: &Git,
    cwd: &Path,
    common: Option<&Path>,
    strict: bool,
    cancel: &CancellationToken,
) -> Result<Homes, GitCommandError> {
    let config = choice_config(git, cwd, common, cancel).await?;
    choices_from_config(cwd, &config, strict)
}

async fn choice_config(
    git: &Git,
    cwd: &Path,
    common: Option<&Path>,
    cancel: &CancellationToken,
) -> Result<String, GitCommandError> {
    let mut call = Call::new(READ, cwd, EXPLICIT_CONFIG_ARGS);
    if let Some(common) = common {
        call.prefix = vec!["--git-dir".into(), common.as_os_str().to_owned()];
    }
    let out = call
        .env_remove("GIT_CONFIG")
        .allow_failure()
        .run(git, cancel)
        .await?;
    if out.exit_code == 1 && out.stdout.is_empty() {
        return Ok(String::new());
    }
    if out.exit_code != 0 {
        return Err(invalid(cwd));
    }
    Ok(out.stdout)
}

/// An in-memory cache key for branch lookups. A remote can change URL without
/// changing its name. Reuse the config we already read and retain no raw URLs.
pub struct BranchSelection {
    pub primary: Option<String>,
    pub revision: u64,
}

/// # Errors
/// If either selected remote is invalid, missing, or Git cannot read its config.
pub async fn branch_selection(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<BranchSelection, GitCommandError> {
    let config = choice_config(git, cwd, None, cancel).await?;
    let primary = explicit_primary_from_config(cwd, &config)?;
    let mut revision = DefaultHasher::new();
    config.hash(&mut revision);
    Ok(BranchSelection {
        primary,
        revision: revision.finish(),
    })
}

fn choices_from_config(cwd: &Path, config: &str, strict: bool) -> Result<Homes, GitCommandError> {
    let mut result = Homes::default();
    let mut names = Vec::new();
    for row in config.split_terminator('\0') {
        let (key, value) = row.split_once('\n').unwrap_or((row, ""));
        match key {
            "vanish.primaryremote" => note_choice(&mut result.primary, value),
            "vanish.mirrorremote" => note_choice(&mut result.mirror, value),
            _ if !value.is_empty() => {
                if let Some(name) = key
                    .strip_prefix("remote.")
                    .and_then(|k| k.strip_suffix(".url"))
                {
                    names.push(name);
                }
            }
            _ => {}
        }
    }
    if strict {
        result.validate(cwd, &names)?;
    }
    Ok(result)
}

/// Reads the explicit primary from the complete output of [`EXPLICIT_CONFIG_ARGS`].
///
/// # Errors
/// If either selected remote is invalid or missing.
pub fn explicit_primary_from_config(
    cwd: &Path,
    config: &str,
) -> Result<Option<String>, GitCommandError> {
    Ok(choices_from_config(cwd, config, true)?.primary)
}

/// Just the explicit, clone-local choice. Absence preserves each caller's legacy policy.
///
/// # Errors
/// If either selected remote is missing, the selection is invalid or Git cannot read it.
pub async fn explicit_primary(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<Option<String>, GitCommandError> {
    Ok(choices(git, cwd, None, true, cancel).await?.primary)
}

pub(crate) async fn primary_in(
    git: &Git,
    cwd: &Path,
    common: &Path,
    cancel: &CancellationToken,
) -> Result<Option<String>, GitCommandError> {
    Ok(choices(git, cwd, Some(common), true, cancel).await?.primary)
}

fn unsafe_push(cwd: &Path) -> GitCommandError {
    GitCommandError::new(
        "GitVcsDriver.pushCurrentBranch",
        cwd,
        "The primary must push to its own single Git URL, separate from the mirror. Check the remote URLs and URL rewrites. Nothing was pushed.",
    )
}

async fn effective_url(
    git: &Git,
    cwd: &Path,
    remote: &str,
    push: bool,
    cancel: &CancellationToken,
) -> Result<String, GitCommandError> {
    let mut args = vec!["remote", "get-url", "--all"];
    if push {
        args.push("--push");
    }
    args.extend(["--", remote]);
    let text = Call::new(READ, cwd, args).stdout(git, cancel).await?;
    let url = text
        .strip_suffix('\n')
        .filter(|s| !s.is_empty() && !s.contains(char::is_control) && !s.contains('\u{fffd}'))
        .ok_or_else(|| unsafe_push(cwd))?;
    Ok(url.to_owned())
}

/// Whether two effective Git addresses resolve to the same repository.
pub async fn same_destination(cwd: &Path, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if let (Some(left), Some(right)) = (host(a), host(b)) {
        return left == right
            && crate::remote_url::normalize_git_remote_url(a)
                == crate::remote_url::normalize_git_remote_url(b);
    }
    let local = |value: &str| {
        if value.starts_with("file://") {
            return url::Url::parse(value).ok()?.to_file_path().ok();
        }
        (!value.contains("://") && host(value).is_none()).then(|| cwd.join(value))
    };
    let (Some(a), Some(b)) = (local(a), local(b)) else {
        return false;
    };
    let (a, b) = tokio::join!(crate::paths::real_path(&a), crate::paths::real_path(&b));
    a == b
}

/// A name is not a destination. Git follows URL rewrites and writes every push URL.
/// Check the effective addresses, without ever putting them in an error or argument.
pub(crate) async fn push_primary(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<Option<String>, GitCommandError> {
    let homes = choices(git, cwd, None, true, cancel).await?;
    let Some(primary) = homes.primary else {
        return Ok(None);
    };
    let mirror_key = format!("remote.{primary}.mirror");
    let as_mirror = Call::new(READ, cwd, ["config", "--bool", "--get", &mirror_key])
        .env_remove("GIT_CONFIG")
        .allow_failure()
        .run(git, cancel)
        .await?;
    if as_mirror.exit_code != 1 && (as_mirror.exit_code != 0 || as_mirror.stdout.trim() != "false")
    {
        return Err(unsafe_push(cwd));
    }
    let (fetch, push) = tokio::try_join!(
        effective_url(git, cwd, &primary, false, cancel),
        effective_url(git, cwd, &primary, true, cancel),
    )?;
    if fetch != push {
        return Err(unsafe_push(cwd));
    }
    if let Some(mirror) = homes.mirror {
        let (read, write) = tokio::try_join!(
            effective_url(git, cwd, &mirror, false, cancel),
            effective_url(git, cwd, &mirror, true, cancel),
        )?;
        if same_destination(cwd, &push, &read).await
            || (write != read && same_destination(cwd, &push, &write).await)
        {
            return Err(unsafe_push(cwd));
        }
    }
    Ok(Some(primary))
}

/// Lists effective fetch addresses without contacting any host.
///
/// # Errors
/// If the clone's config or remote list cannot be read.
pub async fn read(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<Homes, GitCommandError> {
    read_with_config(git, cwd, None, cancel).await
}

/// A panel read includes both Vanish keys from all scopes. It can prove absence.
/// Only the clone's own settings can establish a choice.
pub(crate) async fn read_with_config(
    git: &Git,
    cwd: &Path,
    config: Option<&str>,
    cancel: &CancellationToken,
) -> Result<Homes, GitCommandError> {
    let mut homes = if config.is_some_and(|text| !has_choice(text)) {
        Homes::default()
    } else {
        choices(git, cwd, None, false, cancel).await?
    };
    let listing = Call::new(READ, cwd, ["remote", "-v"])
        .stdout(git, cancel)
        .await?;
    for (name, value) in crate::sync::fetch_urls(&listing) {
        if valid_name(name) {
            homes.remotes.push(Remote {
                name: name.to_owned(),
                host: host(value),
                url: display_url(value),
            });
        }
    }
    Ok(homes)
}

/// Save a choice in the shared Git config. Passing neither name restores the previous Git policy.
///
/// # Errors
/// If a name is missing, the two names coincide, or Git cannot update the config.
pub async fn set(
    driver: &GitDriver,
    cwd: &Path,
    primary: Option<&str>,
    mirror: Option<&str>,
    cancel: &CancellationToken,
) -> Result<(), DriverError> {
    let _guard = driver.lock_shared_config(cwd, cancel).await?;
    let current = read(driver.git(), cwd, cancel).await?;
    let next = Homes {
        primary: primary.map(str::to_owned),
        mirror: mirror.map(str::to_owned),
        ..Homes::default()
    };
    let names: Vec<_> = current
        .remotes
        .iter()
        .map(|remote| remote.name.as_str())
        .collect();
    next.validate(cwd, &names)?;
    // Primary first. An interruption while clearing both leaves a mirror alone, which
    // refuses a push instead of making that mirror the implicit primary.
    let result = async {
        for (key, old, new) in [
            (PRIMARY, current.primary.as_deref(), primary),
            (MIRROR, current.mirror.as_deref(), mirror),
        ] {
            if old == new {
                continue;
            }
            let cmd = match new {
                Some(name) => Cmd::new(
                    WRITE,
                    cwd,
                    ["config", "--local", "--replace-all", key, name],
                ),
                None => Cmd::new(WRITE, cwd, ["config", "--local", "--unset-all", key]),
            };
            driver
                .exec_retrying_config_lock(cmd.unset("GIT_CONFIG"), cancel)
                .await?;
        }
        Ok(())
    }
    .await;
    driver.invalidate_after(cwd).await;
    result
}
