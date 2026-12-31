//! Which branch a branch without an upstream is measured against.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha1::{Digest, Sha1};
use tokio_util::sync::CancellationToken;

use super::exec::{Call, trim_ascii};
use super::{Bounded, CACHE_CAPACITY, Cache, Status, cache_path, is_oid, lock};
use crate::error::GitCommandError;

const TTL: Duration = Duration::from_secs(5 * 60);
const DEFAULT_CANDIDATES: [&str; 2] = ["main", "master"];
const PACKED_NAMES_CAPACITY: usize = 64;
const MAX_PACKED_REFS_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Base {
    /// As people know it.
    pub base_ref: String,
    /// The full ref it is compared through.
    pub comparison_ref: String,
}

impl Base {
    fn remote(remote: &str, branch: &str) -> Self {
        Self {
            base_ref: format!("{remote}/{branch}"),
            comparison_ref: format!("refs/remotes/{remote}/{branch}"),
        }
    }
}

/// Remotes can contain slashes. The longest matching name owns the branch.
pub(super) fn on_primary<S: AsRef<str>>(short: &str, primary: &str, names: &[S]) -> Option<String> {
    let short = trim_ascii(short);
    let branch = names
        .iter()
        .filter_map(|name| short.strip_prefix(name.as_ref())?.strip_prefix('/'))
        .min_by_key(|branch| branch.len())
        .filter(|branch| !branch.is_empty())?;
    Some(format!("refs/remotes/{primary}/{branch}"))
}

/// What the answer depended on.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Trace {
    /// It would differ with the other value of `allow_remote_of_current`.
    pub depends_on_remote_of_current: bool,
    /// A lookup failed and a fallback was taken.
    pub degraded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    cwd: PathBuf,
    ref_name: String,
    allow_remote_of_current: bool,
}

#[derive(Debug, Clone)]
struct Entry {
    base: Option<Base>,
    inputs: Option<String>,
    trace: Trace,
}

#[derive(Debug, Clone)]
struct Packed {
    token: String,
    hash: String,
    names: Arc<HashSet<String>>,
}

pub(super) struct State {
    cache: Cache<Key, Entry>,
    packed: Arc<Mutex<Bounded<PathBuf, Packed>>>,
    merge_bases: Mutex<Bounded<(PathBuf, String, String), String>>,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            cache: Cache::new(CACHE_CAPACITY),
            packed: Arc::new(Mutex::new(Bounded::new(PACKED_NAMES_CAPACITY))),
            merge_bases: Mutex::new(Bounded::new(CACHE_CAPACITY)),
        }
    }
}

fn is_missing(path: &Path) -> bool {
    matches!(
        std::fs::symlink_metadata(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    )
}

/// Reads `packed-refs` when small enough to verify its contents directly rather than trusting
/// size and timestamp. Returns `None` if unreadable, too large, or holding `refs/replace/`.
fn read_verified_packed_ref(common_dir: &Path, full_ref: &str) -> Option<(Option<String>, bool)> {
    let packed_path = common_dir.join("packed-refs");
    let meta = match std::fs::metadata(&packed_path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some((None, false)),
        Err(_) => return None,
    };
    if meta.len() > MAX_PACKED_REFS_BYTES {
        return None;
    }
    let contents = std::fs::read_to_string(&packed_path).ok()?;
    let mut found = None;
    let mut has_replace = false;
    for line in contents.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some((oid, name)) = line.split_once(' ') else {
            continue;
        };
        if name.starts_with("refs/replace/") {
            has_replace = true;
        }
        if name == full_ref && is_oid(oid) {
            found = Some(oid.to_owned());
        }
    }
    Some((found, has_replace))
}

pub(super) fn sha1_hex(parts: &[&[u8]]) -> String {
    let mut hasher = Sha1::new();
    for part in parts {
        hasher.update(part);
        hasher.update([0]);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What tells a file apart from its earlier self without reading it.
fn stat_token(path: &Path) -> std::io::Result<String> {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            #[cfg(unix)]
            let inode = std::os::unix::fs::MetadataExt::ino(&metadata).to_string();
            #[cfg(not(unix))]
            let inode = String::new();
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_millis());
            Ok(format!("{inode}:{}:{modified}", metadata.len()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok("-".to_owned()),
        Err(error) => Err(error),
    }
}

/// Everything base selection reads besides config: which refs exist and each remote's HEAD
/// target, never where a ref points, so commits and fetches keep the answer.
fn refs_stamp(
    common_dir: &Path,
    config: &str,
    cache: &Mutex<Bounded<PathBuf, Packed>>,
) -> std::io::Result<String> {
    let packed_path = common_dir.join("packed-refs");
    let packed_token = stat_token(&packed_path)?;
    let reftable_token = stat_token(&common_dir.join("reftable").join("tables.list"))?;
    let known = lock(cache)
        .get(common_dir)
        .filter(|packed| packed.token == packed_token)
        .cloned();
    let packed = match known {
        Some(packed) => packed,
        None => {
            let contents = match std::fs::read(&packed_path) {
                Ok(contents) => String::from_utf8_lossy_owned(contents),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => return Err(error),
            };
            let names: Vec<&str> = contents
                .split('\n')
                .map(|line| line.split_once(' ').map_or(line, |(_, name)| name))
                .filter(|name| name.starts_with("refs/heads/") || name.starts_with("refs/remotes/"))
                .collect();
            let packed = Packed {
                token: packed_token,
                hash: sha1_hex(&[names.join("\0").as_bytes()]),
                names: Arc::new(names.into_iter().map(str::to_owned).collect()),
            };
            lock(cache).insert(common_dir.to_path_buf(), packed.clone());
            packed
        }
    };
    let mut parts = vec![config.to_owned(), packed.hash, reftable_token];
    let remotes = common_dir.join("refs").join("remotes");
    let mut directories = vec![common_dir.join("refs").join("heads"), remotes.clone()];
    let mut remote_heads = Vec::new();
    let mut at = 0;
    while at < directories.len() {
        let directory = directories[at].clone();
        at += 1;
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let mut entries = entries.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                directories.push(path);
                continue;
            }
            let name = path
                .strip_prefix(common_dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if !packed.names.contains(&name) {
                parts.push(name);
            }
            // A remote name may contain "/", so its HEAD can sit deeper.
            if entry.file_name() == "HEAD"
                && directory != remotes
                && directory.starts_with(&remotes)
            {
                remote_heads.push(path);
            }
        }
    }
    for head in remote_heads {
        let target = match std::fs::read(&head) {
            Ok(target) => String::from_utf8_lossy_owned(target),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "-".to_owned(),
            Err(error) => return Err(error),
        };
        parts.push(format!("{}={target}", head.display()));
    }
    let parts: Vec<&[u8]> = parts.iter().map(String::as_bytes).collect();
    Ok(sha1_hex(&parts))
}

impl Status {
    pub(super) async fn config_value(
        &self,
        cwd: &Path,
        key: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        let output = Call::new(
            "GitVcsDriver.readConfigValue",
            cwd,
            ["config", "--get", key],
        )
        .allow_failure()
        .stdout(self.git(), cancel)
        .await?;
        let value = trim_ascii(&output);
        Ok((!value.is_empty()).then(|| value.to_owned()))
    }

    async fn ref_exists(
        &self,
        operation: &'static str,
        cwd: &Path,
        full_ref: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitCommandError> {
        let output = Call::new(
            operation,
            cwd,
            ["show-ref", "--verify", "--quiet", full_ref],
        )
        .allow_failure()
        .run(self.git(), cancel)
        .await?;
        Ok(output.exit_code == 0)
    }

    pub(super) async fn branch_exists(
        &self,
        cwd: &Path,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitCommandError> {
        let full = format!("refs/heads/{name}");
        let output = Call::new(
            "GitVcsDriver.branchExists",
            cwd,
            ["show-ref", "--verify", "--quiet", &full],
        )
        .allow_failure()
        .timeout(Duration::from_secs(5))
        .run(self.git(), cancel)
        .await?;
        Ok(output.exit_code == 0)
    }

    async fn remote_branch_exists(
        &self,
        cwd: &Path,
        remote: &str,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitCommandError> {
        let full = format!("refs/remotes/{remote}/{branch}");
        self.ref_exists("GitVcsDriver.remoteBranchExists", cwd, &full, cancel)
            .await
    }

    async fn comparison_base(
        &self,
        cwd: &Path,
        base_ref: &str,
        selected: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Option<Base>, GitCommandError> {
        let mut comparison_ref =
            if base_ref.starts_with("refs/heads/") || base_ref.starts_with("refs/remotes/") {
                base_ref.to_owned()
            } else if base_ref.contains('/') && !base_ref.starts_with("refs/") {
                format!("refs/remotes/{base_ref}")
            } else {
                return Ok(None);
            };
        if let (Some(primary), Some(short)) =
            (selected, comparison_ref.strip_prefix("refs/remotes/"))
        {
            let names = self.remote_names(cwd, &[], cancel).await?;
            let Some(name) = on_primary(short, primary, &names) else {
                return Ok(None);
            };
            comparison_ref = name;
        }
        let exists = self
            .ref_exists(
                "GitVcsDriver.resolveComparisonBaseRef",
                cwd,
                &comparison_ref,
                cancel,
            )
            .await?;
        Ok(exists.then(|| Base {
            base_ref: if selected.is_some() && comparison_ref.starts_with("refs/remotes/") {
                comparison_ref.clone()
            } else {
                base_ref.to_owned()
            },
            comparison_ref,
        }))
    }

    /// The upstream of `ref_name`, obeying any explicit choice of primary.
    async fn tracked_remote_base(
        &self,
        cwd: &Path,
        ref_name: &str,
        selected: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Option<Base>, GitCommandError> {
        let spec = format!("{ref_name}@{{upstream}}");
        let output = Call::new(
            "GitVcsDriver.resolveTrackedRemoteBaseRef",
            cwd,
            ["rev-parse", "--symbolic-full-name", &spec],
        )
        .tracking(Some(ref_name), selected)
        .allow_failure()
        .run(self.git(), cancel)
        .await?;
        let comparison_ref = trim_ascii(&output.stdout);
        Ok(comparison_ref
            .strip_prefix("refs/remotes/")
            .filter(|_| output.exit_code == 0)
            .map(|short| Base {
                base_ref: short.to_owned(),
                comparison_ref: comparison_ref.to_owned(),
            }))
    }

    pub(super) async fn find_base(
        &self,
        cwd: &Path,
        ref_name: &str,
        allow_remote_of_current: bool,
        trace: &mut Trace,
        cancel: &CancellationToken,
    ) -> Result<Option<Base>, GitCommandError> {
        let selected = self.selected_primary(cwd, None, cancel).await?;
        let selected = selected.as_deref();
        let configured_ref = self
            .config_value(
                cwd,
                &format!("branch.{ref_name}.vanish-merge-base-ref"),
                cancel,
            )
            .await?;
        if let Some(configured) = configured_ref
            && (configured.starts_with("refs/heads/") || configured.starts_with("refs/remotes/"))
            && let Some(mut base) = self
                .comparison_base(cwd, &configured, selected, cancel)
                .await?
        {
            let short = base
                .comparison_ref
                .strip_prefix("refs/remotes/")
                .unwrap_or(&base.comparison_ref);
            base.base_ref = if self.branch_exists(cwd, short, cancel).await? {
                base.comparison_ref.clone()
            } else {
                short.to_owned()
            };
            return Ok(Some(base));
        }

        let mut recorded = self
            .config_value(cwd, &format!("branch.{ref_name}.vanish-merge-base"), cancel)
            .await?;
        if recorded.is_none() {
            recorded = self
                .config_value(cwd, &format!("branch.{ref_name}.gh-merge-base"), cancel)
                .await?;
        }
        let recorded = recorded.unwrap_or_default();
        let configured = self
            .comparison_base(cwd, &recorded, selected, cancel)
            .await?;
        if configured.is_some()
            && recorded.contains('/')
            && !recorded.starts_with("refs/")
            && self.branch_exists(cwd, &recorded, cancel).await?
        {
            let comparison_ref = format!("refs/heads/{recorded}");
            return Ok(Some(Base {
                base_ref: comparison_ref.clone(),
                comparison_ref,
            }));
        }
        if configured.is_some() {
            return Ok(configured);
        }
        if !recorded.is_empty()
            && recorded != ref_name
            && let Some(tracked) = self
                .tracked_remote_base(cwd, &recorded, selected, cancel)
                .await?
        {
            return Ok(Some(tracked));
        }

        let primary = match selected {
            Some(remote) => Some(remote.to_owned()),
            None => match self.implicit_primary(cwd, cancel).await {
                Ok(primary) => primary,
                Err(_) => {
                    trace.degraded = true;
                    None
                }
            },
        };
        let primary = primary.as_deref();
        for candidate in 0..2 + DEFAULT_CANDIDATES.len() {
            let candidate = match candidate {
                0 => Some(recorded.clone()),
                1 => match primary {
                    Some(remote) => {
                        self.resolve_default_branch(cwd, remote, &[], cancel)
                            .await?
                    }
                    None => None,
                },
                index => Some(DEFAULT_CANDIDATES[index - 2].to_owned()),
            };
            let Some(candidate) = candidate.filter(|c| !c.is_empty()) else {
                continue;
            };
            let remote_prefix = primary
                .filter(|remote| *remote != "origin")
                .map(|remote| format!("{remote}/"));
            let name = if let Some(rest) = candidate.strip_prefix("origin/") {
                rest
            } else if let Some(rest) = remote_prefix
                .as_deref()
                .and_then(|prefix| candidate.strip_prefix(prefix))
            {
                rest
            } else {
                &candidate
            };
            if name.is_empty() {
                continue;
            }
            if name == ref_name {
                // Without `allow_remote_of_current` the answer it would have given is unknown.
                trace.depends_on_remote_of_current = true;
                if allow_remote_of_current {
                    if let Some(tracked) = self
                        .tracked_remote_base(cwd, ref_name, selected, cancel)
                        .await?
                    {
                        return Ok(Some(tracked));
                    }
                    trace.depends_on_remote_of_current = false;
                    if let Some(remote) = primary
                        && self.remote_branch_exists(cwd, remote, name, cancel).await?
                    {
                        trace.depends_on_remote_of_current = true;
                        return Ok(Some(Base::remote(remote, name)));
                    }
                }
                continue;
            }
            if let Some(remote) = primary
                && self.remote_branch_exists(cwd, remote, name, cancel).await?
            {
                return Ok(Some(Base::remote(remote, name)));
            }
            if self.branch_exists(cwd, name, cancel).await? {
                return Ok(Some(Base {
                    base_ref: name.to_owned(),
                    comparison_ref: format!("refs/heads/{name}"),
                }));
            }
        }
        Ok(None)
    }

    pub(super) async fn base_inputs_with(
        &self,
        cwd: &Path,
        known_common_dir: Option<&Path>,
        known_config: Option<&str>,
        cancel: &CancellationToken,
    ) -> Option<String> {
        let common_dir = match known_common_dir {
            Some(common) => common.to_path_buf(),
            None => self.layout(cwd, cancel).await.ok()??.common_dir.clone(),
        };
        let owned_config;
        let config = match known_config {
            Some(config) => config,
            None => {
                owned_config = Call::new(
                    "GitVcsDriver.readBaseBranchInputsStamp",
                    cwd,
                    ["config", "--list", "-z"],
                )
                .allow_failure()
                .run(self.git(), cancel)
                .await
                .ok()?;
                if owned_config.exit_code != 0 {
                    return None;
                }
                &owned_config.stdout
            }
        };
        let config = config.to_owned();
        let packed = Arc::clone(&self.inner.base.packed);
        tokio::task::spawn_blocking(move || refs_stamp(&common_dir, &config, &packed))
            .await
            .ok()?
            .ok()
    }

    /// Resolves a commit OID from a loose ref or a small verified `packed-refs` file.
    pub(super) fn resolve_commit_oid(&self, common_dir: &Path, full_ref: &str) -> Option<String> {
        let loose = common_dir.join(full_ref);
        match std::fs::read_to_string(&loose) {
            Ok(text) => {
                let oid = trim_ascii(&text);
                return is_oid(oid).then(|| oid.to_owned());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
        let (oid, _) = read_verified_packed_ref(common_dir, full_ref)?;
        oid
    }

    /// Key for caching `git merge-base`, only when the commit graph cannot change under the OIDs
    /// (no shallow file, grafts, replace refs, reftable, or env overrides).
    pub(super) fn merge_base_cache_key(
        &self,
        common_dir: &Path,
        full_ref: &str,
        head_oid: &str,
    ) -> Option<(PathBuf, String, String)> {
        let git = self.git();
        if !is_oid(head_oid)
            || git.environment(&[], "GIT_SHALLOW_FILE").is_some()
            || git.environment(&[], "GIT_GRAFT_FILE").is_some()
            || git.environment(&[], "GIT_REPLACE_REF_BASE").is_some()
            || !is_missing(&common_dir.join("shallow"))
            || !is_missing(&common_dir.join("info").join("grafts"))
            || !is_missing(&common_dir.join("reftable").join("tables.list"))
        {
            return None;
        }
        let replace_clean = match std::fs::read_dir(common_dir.join("refs").join("replace")) {
            Ok(mut entries) => entries.next().is_none(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
        };
        if !replace_clean {
            return None;
        }
        let loose = common_dir.join(full_ref);
        let (base_oid, has_replace) = match std::fs::read_to_string(&loose) {
            Ok(text) => {
                let oid = trim_ascii(&text);
                if !is_oid(oid) {
                    return None;
                }
                let (_, has_replace) = read_verified_packed_ref(common_dir, "")?;
                (oid.to_owned(), has_replace)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let (oid, has_replace) = read_verified_packed_ref(common_dir, full_ref)?;
                (oid?, has_replace)
            }
            Err(_) => return None,
        };
        if has_replace {
            return None;
        }
        let (a, b) = if base_oid.as_str() <= head_oid {
            (base_oid, head_oid.to_owned())
        } else {
            (head_oid.to_owned(), base_oid)
        };
        Some((common_dir.to_path_buf(), a, b))
    }

    pub(super) fn peek_merge_base(&self, key: &(PathBuf, String, String)) -> Option<String> {
        if key.1 == key.2 {
            return Some(key.1.clone());
        }
        lock(&self.inner.base.merge_bases).get(key).cloned()
    }

    pub(super) fn store_merge_base(&self, key: (PathBuf, String, String), oid: String) {
        if is_oid(&oid) {
            lock(&self.inner.base.merge_bases).insert(key, oid);
        }
    }

    /// Returns the cached base if `known_inputs` already matches its stamp.
    pub(super) fn peek_base(
        &self,
        cwd: &Path,
        ref_name: &str,
        allow_remote_of_current: bool,
        known_inputs: &str,
    ) -> Option<Option<Base>> {
        let key = Key {
            cwd: cache_path(cwd),
            ref_name: ref_name.to_owned(),
            allow_remote_of_current,
        };
        let cached = self.inner.base.cache.peek(&key)?;
        (cached.inputs.as_deref() == Some(known_inputs)).then_some(cached.base)
    }

    /// The base a review of `branch` compares with, which may be the branch's own remote
    /// counterpart: the name shown and the ref Git is given.
    ///
    /// # Errors
    /// If Git cannot be asked.
    pub async fn review_base(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<(String, String)>, GitCommandError> {
        let base = self
            .base_without_upstream(cwd, branch, true, cancel)
            .await?;
        Ok(base.map(|base| (base.base_ref, base.comparison_ref)))
    }

    /// The base of `ref_name`, cached until its config or the set of refs changes.
    pub(super) async fn base_without_upstream(
        &self,
        cwd: &Path,
        ref_name: &str,
        allow_remote_of_current: bool,
        cancel: &CancellationToken,
    ) -> Result<Option<Base>, GitCommandError> {
        self.base_without_upstream_with(cwd, ref_name, allow_remote_of_current, None, cancel)
            .await
    }

    pub(super) async fn base_without_upstream_with(
        &self,
        cwd: &Path,
        ref_name: &str,
        allow_remote_of_current: bool,
        known_inputs: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Option<Base>, GitCommandError> {
        let key = Key {
            cwd: cache_path(cwd),
            ref_name: ref_name.to_owned(),
            allow_remote_of_current,
        };
        let cache = &self.inner.base.cache;
        if let Some(cached) = cache.peek(&key) {
            let owned;
            let inputs = match known_inputs {
                Some(known) => Some(known),
                None => {
                    owned = self.base_inputs_with(cwd, None, None, cancel).await;
                    owned.as_deref()
                }
            };
            if inputs.is_some() && inputs == cached.inputs.as_deref() {
                return Ok(cached.base);
            }
            cache.invalidate(&key);
        }
        let load = async {
            let inputs = match known_inputs {
                Some(known) => Some(known.to_owned()),
                None => self.base_inputs_with(&key.cwd, None, None, cancel).await,
            };
            let mut trace = Trace::default();
            let base = self
                .find_base(
                    &key.cwd,
                    ref_name,
                    allow_remote_of_current,
                    &mut trace,
                    cancel,
                )
                .await?;
            Ok::<_, GitCommandError>(Entry {
                base,
                inputs,
                trace,
            })
        };
        let entry = cache.get_or_load(&key, |_| TTL, load).await?;
        // A fallback forced by a failed lookup must not outlive the failure.
        if entry.trace.degraded || entry.inputs.is_none() {
            cache.invalidate(&key);
        } else if !entry.trace.depends_on_remote_of_current {
            let other = Key {
                allow_remote_of_current: !allow_remote_of_current,
                ..key
            };
            cache.set(other, entry.clone(), TTL);
        }
        Ok(entry.base)
    }

    /// Commits of `head` that are not on the base of `ref_name`.
    pub(super) async fn ahead_of_base_with(
        &self,
        cwd: &Path,
        ref_name: &str,
        head: &str,
        known_inputs: Option<&str>,
        speculative: Option<(&str, u64)>,
        cancel: &CancellationToken,
    ) -> Result<u64, GitCommandError> {
        let Some(base) = self
            .base_without_upstream_with(cwd, ref_name, false, known_inputs, cancel)
            .await?
        else {
            return Ok(0);
        };
        if let Some((spec_ref, count)) = speculative
            && spec_ref == base.comparison_ref
        {
            return Ok(count);
        }
        let range = format!("{}..{head}", base.comparison_ref);
        let output = Call::new(
            "GitVcsDriver.computeAheadCountAgainstBase",
            cwd,
            ["rev-list", "--count", "--end-of-options", &range],
        )
        .allow_failure()
        .run(self.git(), cancel)
        .await?;
        if output.exit_code != 0 {
            return Ok(0);
        }
        Ok(output.stdout.trim().parse().unwrap_or(0))
    }
}
