//! The cheap reads a remote poll and an explicit refresh start with: everything the remote
//! status depends on in a few spawns, and a snapshot of the refs.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::base::{Trace, on_primary, sha1_hex};
use super::exec::{Call, trim_ascii};
use super::local::{METADATA_MAX_OUTPUT_BYTES, is_default_name};
use super::types::RemoteDetails;
use super::{
    Bounded, CACHE_CAPACITY, Status, cache_path, checkout_of, environment_keys, git_dir_args,
    is_oid, lock, parse_remote_head,
};
use crate::checkpoint::CHECKPOINT_REFS_PREFIX;
use crate::paths;

const INPUTS: &str = "GitVcsDriver.readStatusInputs";
const PICKER: &str = "GitVcsDriver.readBranchPickerRefs";
const DEFAULT_CANDIDATES: [&str; 2] = ["main", "master"];
const WORKTREES_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct State {
    /// The last ref snapshot digest of each directory.
    snapshots: Mutex<Bounded<PathBuf, String>>,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            snapshots: Mutex::new(Bounded::new(CACHE_CAPACITY)),
        }
    }
}

/// A remote status read from the refs and config alone.
#[derive(Debug, Clone)]
pub struct PollStatus {
    /// Changes when anything the local status depends on besides the files does.
    pub input_stamp: String,
    pub refs_generation: u64,
    pub details: RemoteDetails,
    cwd: PathBuf,
    branch: Option<String>,
    common_dir: PathBuf,
}

struct Inputs {
    stamp: String,
    remote_base: Option<String>,
    common_dir: PathBuf,
    refs_generation: u64,
    details: RemoteDetails,
}

struct Ref<'a> {
    commit: &'a str,
    symref: &'a str,
    upstream: &'a str,
    tracking: &'a str,
}

fn is_branch_ref(name: &str) -> bool {
    name.strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/remotes/"))
        .is_some_and(|rest| {
            !rest.is_empty()
                && !rest
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, '*' | '?' | '[' | '\\' | '\u{fffd}'))
        })
}

/// `ahead 1, behind 2`, as `%(upstream:track,nobracket)` writes it.
fn tracking_counts(tracking: &str) -> Option<(u64, u64)> {
    if tracking.is_empty() {
        return Some((0, 0));
    }
    let (ahead, rest) = match tracking.strip_prefix("ahead ") {
        Some(rest) => match rest.split_once(", ") {
            Some((ahead, rest)) => (ahead.parse().ok()?, rest),
            None => (rest.parse().ok()?, ""),
        },
        None => (0, tracking),
    };
    let behind = match rest.strip_prefix("behind ") {
        Some(behind) => behind.parse().ok()?,
        None if rest.is_empty() => 0,
        None => return None,
    };
    Some((ahead, behind))
}

fn filter_checkpoint_refs(listing: &str) -> String {
    let prefix = format!("{CHECKPOINT_REFS_PREFIX}/");
    listing
        .split_inclusive('\n')
        .filter(|line| {
            !line
                .split_once(' ')
                .is_some_and(|(_, name)| name.starts_with(&prefix))
        })
        .collect()
}

/// A trace line, which shares stderr with warnings about skipped refs.
fn is_trace(line: &str) -> bool {
    if line.starts_with('{') {
        return serde_json::from_str::<serde_json::Value>(line)
            .is_ok_and(|record| record["event"].is_string() && record["sid"].is_string());
    }
    // `12:00:00.000000 file.c:12   ...`
    let mut words = line.split_whitespace();
    let time = words.next().unwrap_or_default();
    let location = words.next().unwrap_or_default();
    time.len() > 9
        && time
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ':' | '.'))
        && location.contains(':')
}

/// The branch a detached worktree rebases or bisects, which stays in use.
fn operation_branch(worktree: &Path) -> Option<String> {
    let read = |path: PathBuf| {
        std::fs::read_to_string(path)
            .map(|text| text.trim().to_owned())
            .unwrap_or_default()
    };
    let dot_git = worktree.join(".git");
    let git_file = read(dot_git.clone());
    let git_dir = git_file
        .strip_prefix("gitdir: ")
        .map_or(dot_git, |target| paths::resolve(worktree, target));
    for state in ["rebase-merge", "rebase-apply"] {
        let head = read(git_dir.join(state).join("head-name"));
        if let Some(branch) = head.strip_prefix("refs/heads/") {
            return Some(branch.to_owned());
        }
    }
    Some(read(git_dir.join("BISECT_START"))).filter(|branch| !branch.is_empty())
}

/// Which existing worktree holds which branch.
fn worktree_stamp(listing: &str, common_dir: &Path) -> String {
    let mut entries = Vec::new();
    let (mut path, mut branch, mut prunable) = (None::<PathBuf>, None::<String>, false);
    for field in listing.split('\0') {
        if let Some(value) = field.strip_prefix("worktree ") {
            (path, branch, prunable) = (Some(PathBuf::from(value)), None, false);
        } else if let Some(value) = field.strip_prefix("branch refs/heads/") {
            branch = Some(value.to_owned());
        } else if field == "prunable" || field.starts_with("prunable ") {
            prunable = true;
        } else if field == "detached" {
            branch = path.as_deref().and_then(operation_branch);
        } else if field.is_empty()
            && let (Some(path), Some(branch)) = (path.take(), branch.take())
            && !prunable
        {
            let path = paths::resolve(&path, ".");
            // Without core.worktree, Git reports a separate git dir as the main checkout.
            if path != paths::resolve(common_dir, ".") && path.exists() {
                entries.push(format!("{branch}\0{}", path.display()));
            }
        }
    }
    entries.sort_unstable();
    entries.join("\n")
}

impl Status {
    /// The remote status without comparing anything git has to walk, or `None` when only the
    /// full read can answer.
    pub async fn read_poll(
        &self,
        cwd: &Path,
        branch: Option<&str>,
        refresh_upstream: bool,
        cancel: &CancellationToken,
    ) -> Option<PollStatus> {
        // Boxed, as the layers above would otherwise carry this large future on the stack.
        Box::pin(self.read_poll_inputs(cwd, branch, refresh_upstream, cancel)).await
    }

    async fn read_poll_inputs(
        &self,
        cwd: &Path,
        branch: Option<&str>,
        refresh_upstream: bool,
        cancel: &CancellationToken,
    ) -> Option<PollStatus> {
        let inputs = self
            .read_inputs(cwd, branch, refresh_upstream, cancel)
            .await?;
        let mut details = inputs.details;
        let base_ahead = match &inputs.remote_base {
            Some(base) if !details.has_upstream || !details.is_default_branch => {
                let range = format!("{base}..HEAD");
                let output = Call::new(
                    "GitVcsDriver.computeAheadCountAgainstBase",
                    cwd,
                    ["rev-list", "--count", "--end-of-options", &range],
                )
                .allow_failure()
                .run(self.git(), cancel)
                .await
                .ok()?;
                if output.exit_code == 0 {
                    output.stdout.trim().parse().unwrap_or(0)
                } else {
                    0
                }
            }
            _ => 0,
        };
        if !details.has_upstream {
            details.ahead_count = base_ahead;
        }
        details.ahead_of_default_count = if details.is_default_branch {
            0
        } else {
            base_ahead
        };
        Some(PollStatus {
            input_stamp: inputs.stamp,
            refs_generation: inputs.refs_generation,
            details,
            cwd: cwd.to_path_buf(),
            branch: branch.map(str::to_owned),
            common_dir: inputs.common_dir,
        })
    }

    /// The stamp to remember once the lookups that followed a poll have run: read again when
    /// the server saw refs move meanwhile.
    pub async fn stamp_after_lookup(
        &self,
        poll: &PollStatus,
        cancel: &CancellationToken,
    ) -> Option<String> {
        if self.inner.refs.current(&poll.common_dir) == poll.refs_generation {
            return Some(poll.input_stamp.clone());
        }
        self.read_inputs(&poll.cwd, poll.branch.as_deref(), false, cancel)
            .await
            .map(|inputs| inputs.stamp)
    }

    async fn read_inputs(
        &self,
        cwd: &Path,
        branch: Option<&str>,
        refresh_upstream: bool,
        cancel: &CancellationToken,
    ) -> Option<Inputs> {
        let overridden = ["GIT_REPLACE_REF_BASE", "GIT_SHALLOW_FILE", "GIT_GRAFT_FILE"]
            .iter()
            .any(|name| {
                self.git()
                    .environment(&[], name)
                    .is_some_and(|value| !value.is_empty())
            });
        if overridden {
            return None;
        }
        let mut layout_args = vec![
            "rev-parse",
            "--path-format=absolute",
            "--absolute-git-dir",
            "--git-common-dir",
            "--show-toplevel",
            "--git-path",
            "shallow",
            "--git-path",
            "info/grafts",
        ];
        if branch.is_none() {
            layout_args.push("HEAD");
        }
        let mut config_call = Call::new(INPUTS, cwd, ["config", "--includes", "--list", "-z"]);
        // Only `git config` honors `GIT_CONFIG`; `git remote` reads the full config stack.
        for key in environment_keys("GIT_CONFIG") {
            config_call = config_call.env_remove(key);
        }
        let (layout, config) = tokio::join!(
            Call::new(INPUTS, cwd, layout_args).run(self.git(), cancel),
            config_call.run(self.git(), cancel),
        );
        let (layout, config) = (layout.ok()?, config.ok()?);
        let fields: Vec<&str> = crate::git::chomp(&layout.stdout).split('\n').collect();
        if fields.len() != if branch.is_none() { 6 } else { 5 }
            || !fields[..5]
                .iter()
                .all(|field| Path::new(field).is_absolute())
            || config.stdout.contains('\u{fffd}')
        {
            return None;
        }
        let [git_dir, common, root, shallow_path, grafts_path] =
            [fields[0], fields[1], fields[2], fields[3], fields[4]];
        let detached = fields.get(5).copied();
        if detached.is_some_and(|oid| !is_oid(oid)) {
            return None;
        }
        let common_dir = paths::real_path(paths::resolve(cwd, common)).await;
        let selected = self
            .selected_primary(cwd, Some(&config.stdout), cancel)
            .await
            .ok()?;
        if refresh_upstream {
            let head_ref = branch.map_or_else(String::new, |b| format!("refs/heads/{b}"));
            if let Err(error) = self
                .refresh_upstream_if_stale(
                    cwd,
                    Some(&head_ref),
                    Some(selected.as_deref()),
                    false,
                    cancel,
                )
                .await
            {
                tracing::debug!(%error, "could not refresh the upstream");
            }
        }
        let refs_generation = self.inner.refs.current(&common_dir);

        let branch_prefix = branch.map(|branch| format!("branch.{branch}."));
        let is_current_key = |key: &str| {
            branch_prefix
                .as_deref()
                .is_some_and(|prefix| key.rfind('.').is_some_and(|dot| &key[..=dot] == prefix))
        };
        let rows: Vec<(&str, &str)> = config
            .stdout
            .split('\0')
            .map(|row| row.split_once('\n').unwrap_or((row, "")))
            .collect();
        // `git remote` lists `remote.<name>.*` subsections in byte order, skipping names Git
        // rejects for starting with "/".
        let mut remote_names: Vec<&str> = rows
            .iter()
            .filter_map(|(key, _)| {
                let rest = key
                    .strip_prefix("remote.")
                    .filter(|r| !r.starts_with('/'))?;
                let (name, _) = rest.rsplit_once('.')?;
                (!name.is_empty()).then_some(name)
            })
            .collect();
        remote_names.sort_unstable();
        remote_names.dedup();
        let branch_config: HashMap<&str, &str> = rows
            .iter()
            .filter(|(key, _)| is_current_key(key))
            .copied()
            .collect();
        let value = |name: &str| {
            let key = format!("{}{name}", branch_prefix.as_deref().unwrap_or_default());
            branch_config.get(key.as_str()).copied()
        };
        let trimmed = |name: &str| value(name).map(trim_ascii).filter(|v| !v.is_empty());
        let configured_ref = trimmed("vanish-merge-base-ref");
        let explicit = configured_ref
            .or_else(|| trimmed("vanish-merge-base"))
            .or_else(|| trimmed("gh-merge-base"));
        let remote_base = explicit.and_then(|name| name.strip_prefix("refs/remotes/"));
        let comparison = match (remote_base, selected.as_deref()) {
            (Some(short), Some(primary)) => {
                // git remote prints one trimmed name per line. Defer unusual names and
                // config overrides to the full lookup.
                let ordinary = self.git().environment(&[], "GIT_CONFIG").is_none()
                    && remote_names
                        .iter()
                        .all(|name| !name.contains('\n') && *name == trim_ascii(name));
                if ordinary && explicit.is_some_and(is_branch_ref) {
                    on_primary(short, primary, &remote_names)
                } else {
                    None
                }
            }
            _ => explicit.map(str::to_owned),
        };
        // A same-named local branch changes the label for a recorded remote base.
        let explicit_alias = comparison
            .as_deref()
            .filter(|_| configured_ref.is_some())
            .and_then(|r| r.strip_prefix("refs/remotes/"))
            .map(|rest| format!("refs/heads/{rest}"));
        let head_ref = branch.map(|branch| format!("refs/heads/{branch}"));
        let primary = selected
            .as_deref()
            .or_else(|| crate::homes::default_remote(remote_names.iter().copied()));
        let primary_head = primary.map(|remote| format!("refs/remotes/{remote}/HEAD"));
        let expected_upstream = match (
            selected.as_deref().or_else(|| value("remote")),
            value("merge"),
        ) {
            (Some("."), merge) => merge.map(str::to_owned),
            (Some(remote), Some(merge)) if !remote.is_empty() => merge
                .strip_prefix("refs/heads/")
                .map(|name| format!("refs/remotes/{remote}/{name}")),
            _ => None,
        };
        let candidates = DEFAULT_CANDIDATES.iter().flat_map(|name| {
            std::iter::once(format!("refs/heads/{name}"))
                .chain(primary.map(|remote| format!("refs/remotes/{remote}/{name}")))
        });
        let mut requested: Vec<String> = Vec::new();
        for name in [
            head_ref.clone(),
            primary_head.clone(),
            Some("refs/remotes/origin/HEAD".to_owned()),
            expected_upstream.clone(),
            comparison.clone(),
            explicit_alias.clone(),
        ]
        .into_iter()
        .flatten()
        .chain(candidates)
        {
            if is_branch_ref(&name) && !requested.contains(&name) {
                requested.push(name);
            }
        }
        if [&head_ref, &primary_head]
            .into_iter()
            .flatten()
            .any(|name| !requested.contains(name))
        {
            return None;
        }

        let read_graph_file = |path: &str| match std::fs::read(path) {
            Ok(bytes) => Some(String::from_utf8_lossy_owned(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
            Err(_) => None,
        };
        let format = "--format=%(refname)%00%(objectname)%00%(symref)%00%(upstream)%00%(upstream:track,nobracket)";
        let args = ["for-each-ref", format, "--"]
            .into_iter()
            .chain(requested.iter().map(String::as_str))
            .chain(["refs/replace"]);
        let listed = Call::new(INPUTS, cwd, args)
            .tracking(branch, selected.as_deref())
            .env("LC_ALL", "C")
            .max_output(64 * 1024)
            .run(self.git(), cancel)
            .await
            .ok()?;
        let shallow = read_graph_file(shallow_path)?;
        let grafts = read_graph_file(grafts_path)?;
        if !listed.stderr.is_empty() || listed.stdout.contains('\u{fffd}') {
            return None;
        }
        let by_name: HashMap<&str, Ref<'_>> = listed
            .stdout
            .split('\n')
            .filter_map(|row| {
                let mut fields = row.split('\0');
                let name = fields.next().filter(|name| !name.is_empty())?;
                let commit = fields.next().filter(|commit| !commit.is_empty())?;
                Some((
                    name,
                    Ref {
                        commit,
                        symref: fields.next()?,
                        upstream: fields.next()?,
                        tracking: fields.next()?,
                    },
                ))
            })
            .collect();
        if by_name.keys().any(|name| name.starts_with("refs/replace/")) {
            return None;
        }
        let mut exact: HashMap<String, Option<String>> = HashMap::new();
        // Ref filters compare names literally. A loose ref can resolve under another spelling on
        // a case-insensitive file system.
        macro_rules! oid_of {
            ($name:expr) => {{
                let name: &str = $name;
                if let Some(listed) = by_name.get(name) {
                    Some(listed.commit.to_owned())
                } else if let Some(known) = exact.get(name) {
                    known.clone()
                } else {
                    let output = Call::new(INPUTS, cwd, ["show-ref", "--verify", "--hash", name])
                        .allow_failure()
                        .run(self.git(), cancel)
                        .await
                        .ok()?;
                    let text = trim_ascii(&output.stdout);
                    let found = (output.exit_code == 0 && is_oid(text)).then(|| text.to_owned());
                    exact.insert(name.to_owned(), found.clone());
                    found
                }
            }};
        }

        let head = head_ref.as_deref().and_then(|name| by_name.get(name));
        let head_oid = detached
            .map(str::to_owned)
            .or_else(|| head.map(|head| head.commit.to_owned()));
        if head.is_some_and(|head| !head.symref.is_empty()) {
            return None;
        }
        if let Some(head_ref) = &head_ref
            && head.is_none()
        {
            // An unborn branch has no ref, so for-each-ref cannot see the upstream its config
            // still names. The full read reports that upstream.
            if oid_of!(head_ref).is_some() || expected_upstream.is_some() {
                return None;
            }
        }

        let git_dir_args_none: [String; 0] = [];
        macro_rules! default_of {
            ($remote:expr) => {{
                let remote: &str = $remote;
                match by_name.get(format!("refs/remotes/{remote}/HEAD").as_str()) {
                    Some(row) => parse_remote_head(row.symref, remote),
                    None => self
                        .resolve_default_branch(cwd, remote, &git_dir_args_none, cancel)
                        .await
                        .ok()?,
                }
            }};
        }
        let primary_default = match primary {
            Some(remote) => default_of!(remote),
            None => None,
        };
        if let (Some(remote), Some(default)) = (primary, &primary_default)
            && (default.starts_with("origin/") || default.starts_with(&format!("{remote}/")))
        {
            return None;
        }
        if primary.is_none()
            && primary_default
                .as_deref()
                .is_some_and(|d| d.starts_with("origin/"))
        {
            return None;
        }
        let default_branch = match primary {
            _ if selected.is_some() => primary_default.clone(),
            None | Some("origin") => primary_default.clone(),
            Some(_) => default_of!("origin").or_else(|| primary_default.clone()),
        };
        let is_default = is_default_name(branch, default_branch.as_deref());
        if head.is_some_and(|head| {
            !head.upstream.is_empty() && Some(head.upstream) != expected_upstream.as_deref()
        }) {
            return None;
        }
        let upstream_name = head.map_or("", |head| head.upstream);
        let tracking = head.map_or("", |head| head.tracking);
        let upstream_ref = if tracking == "gone" || upstream_name.is_empty() {
            None
        } else {
            // The full read resolves aliases and unusual refspec layouts with rev-parse.
            let row = by_name.get(upstream_name)?;
            if !row.symref.is_empty() {
                return None;
            }
            Some(
                upstream_name
                    .strip_prefix("refs/heads/")
                    .or_else(|| upstream_name.strip_prefix("refs/remotes/"))
                    .unwrap_or(upstream_name)
                    .to_owned(),
            )
        };
        let (ahead, behind) = match &upstream_ref {
            Some(_) => tracking_counts(tracking)?,
            None => (0, 0),
        };
        let needs_remote_base = upstream_ref.is_none() || !is_default;

        macro_rules! base_for {
            ($allow_current:expr) => {{
                let mut found: Option<(String, String, Option<String>)> = None;
                if let Some(branch) = branch
                    && head_oid.is_some()
                {
                    let names = [primary_default.as_deref()]
                        .into_iter()
                        .flatten()
                        .chain(DEFAULT_CANDIDATES);
                    for name in names {
                        if name == branch && !$allow_current {
                            continue;
                        }
                        if name == branch
                            && let Some(head) = head
                            && head.upstream.starts_with("refs/remotes/")
                            && head.tracking != "gone"
                            && let Some(commit) = oid_of!(head.upstream)
                        {
                            found = Some((head.upstream.to_owned(), commit, None));
                            break;
                        }
                        if let Some(remote) = primary {
                            let full = format!("refs/remotes/{remote}/{name}");
                            let from_head = (Some(name) == primary_default.as_deref())
                                .then(|| {
                                    by_name.get(format!("refs/remotes/{remote}/HEAD").as_str())
                                })
                                .flatten()
                                .map(|row| row.commit.to_owned());
                            let commit = match from_head {
                                Some(commit) => Some(commit),
                                None => oid_of!(&full),
                            };
                            if let Some(commit) = commit {
                                found = Some((full, commit, None));
                                break;
                            }
                        }
                        if name != branch {
                            let full = format!("refs/heads/{name}");
                            if let Some(commit) = oid_of!(&full) {
                                found = Some((full, commit, None));
                                break;
                            }
                        }
                    }
                }
                found
            }};
        }

        let resolved = match comparison.as_deref() {
            Some(name) if remote_base.is_some() && selected.is_some() => {
                by_name.get(name).map(|row| (name, row.commit.to_owned()))
            }
            Some(name) if is_branch_ref(name) => oid_of!(name).map(|oid| (name, oid)),
            _ => None,
        };
        let (local_base, remote_base) = match (explicit, resolved, branch) {
            (_, Some((name, oid)), _) => (
                Some((name.to_owned(), oid, None)),
                needs_remote_base.then(|| name.to_owned()),
            ),
            (Some(_), None, Some(branch)) if head_oid.is_some() => {
                // Short bases can resolve through another branch's upstream before the default
                // candidates are considered.
                let mut trace = Trace::default();
                let selected = self
                    .find_base(cwd, branch, true, &mut trace, cancel)
                    .await
                    .ok()?;
                let remote = if needs_remote_base && trace.depends_on_remote_of_current {
                    self.find_base(cwd, branch, false, &mut trace, cancel)
                        .await
                        .ok()?
                } else {
                    selected.clone()
                };
                let local = match selected {
                    Some(base) => {
                        let oid = oid_of!(&base.comparison_ref)?;
                        Some((base.comparison_ref, oid, Some(base.base_ref)))
                    }
                    None => None,
                };
                if trace.degraded {
                    return None;
                }
                let remote = remote
                    .filter(|_| needs_remote_base)
                    .map(|base| base.comparison_ref);
                (local, remote)
            }
            _ => {
                let local = base_for!(true);
                let remote = if needs_remote_base {
                    base_for!(false).map(|(name, ..)| name)
                } else {
                    None
                };
                (local, remote)
            }
        };
        let alias_exists = match &explicit_alias {
            Some(alias) => oid_of!(alias).is_some(),
            None => false,
        };
        let config_rows: Vec<&(&str, &str)> = rows
            .iter()
            .filter(|(key, _)| !key.starts_with("branch.") || is_current_key(key))
            .collect();
        let encoded = serde_json::to_vec(&(
            (git_dir, root, branch, &head_oid, &shallow, &grafts),
            (&remote_names, &default_branch, &local_base, alias_exists),
            config_rows,
        ))
        .ok()?;
        Some(Inputs {
            stamp: sha1_hex(&[&encoded]),
            remote_base,
            common_dir,
            refs_generation,
            details: RemoteDetails {
                is_repo: true,
                has_primary_remote: primary.is_some(),
                default_branch,
                is_default_branch: is_default,
                branch: branch.map(str::to_owned),
                has_upstream: upstream_ref.is_some(),
                upstream_ref,
                ahead_count: ahead,
                behind_count: behind,
                ahead_of_default_count: 0,
            },
        })
    }

    /// The refs as a branch list would show them, or `None` when git's listing cannot be
    /// trusted.
    async fn picker_refs(&self, cwd: &Path, cancel: &CancellationToken) -> Option<String> {
        // show-ref checks that every object exists. Git 2.45+ can list HEAD and refs together
        // without opening them.
        let root_refs = self.git_at_least(cwd, 45, cancel).await;
        let exclude = format!("--exclude={CHECKPOINT_REFS_PREFIX}/**");
        let args: Vec<&OsStr> = if root_refs {
            [
                "for-each-ref",
                "--include-root-refs",
                "--format=%(objectname) %(refname)",
                &exclude,
                "HEAD",
                "refs/",
            ]
            .map(OsStr::new)
            .to_vec()
        } else {
            ["show-ref", "--head"].map(OsStr::new).to_vec()
        };
        // Keeps source locations, so traces can be told from warnings.
        let listed = Call::new(PICKER, cwd, args)
            .allow_failure()
            .max_output(METADATA_MAX_OUTPUT_BYTES)
            .env("GIT_TRACE_BARE", "0")
            .env("GIT_TRACE2_BRIEF", "0")
            .env("GIT_TRACE2_PERF_BRIEF", "0")
            .run(self.git(), cancel)
            .await
            .ok()?;
        // Git can warn about skipped refs and still exit zero.
        let warned = listed
            .stderr
            .lines()
            .any(|line| !line.is_empty() && !is_trace(line));
        if listed.exit_code != 0 || listed.stdout.is_empty() || listed.stderr_truncated || warned {
            return None;
        }
        let refs = if root_refs {
            listed.stdout
        } else {
            filter_checkpoint_refs(&listed.stdout)
        };
        let head = Call::new(PICKER, cwd, ["symbolic-ref", "--quiet", "HEAD"])
            .allow_failure()
            .run(self.git(), cancel)
            .await
            .ok()?;
        // Exit 1 means a detached HEAD; anything else needs a full read.
        if !matches!(head.exit_code, 0 | 1) {
            return None;
        }
        // Deepening a shallow clone changes ancestry without moving refs.
        let common_dir = self.common_dir(cwd, cancel).await.ok()?;
        let shallow = match std::fs::read(common_dir.join("shallow")) {
            Ok(bytes) => String::from_utf8_lossy_owned(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(_) => return None,
        };
        let config = crate::homes::config_stamp(&common_dir).await;
        Some(format!("{refs}\0{}\0{shallow}\0{config:?}", head.stdout))
    }

    async fn worktree_stamp(
        &self,
        common_dir: &Path,
        cancel: &CancellationToken,
    ) -> Option<String> {
        let cwd = checkout_of(common_dir);
        let mut args = git_dir_args(common_dir);
        args.extend(["worktree", "list", "--porcelain", "-z"].map(str::to_owned));
        let call = |args: &[String]| {
            Call::new("GitVcsDriver.readWorktreeBranchPaths", cwd, args)
                .allow_failure()
                .max_output(METADATA_MAX_OUTPUT_BYTES)
        };
        let mut listed = call(&args).run(self.git(), cancel).await.ok()?;
        // Before 2.36 Git rejects `-z`.
        if listed.exit_code != 0 {
            args.pop();
            listed = call(&args).run(self.git(), cancel).await.ok()?;
            listed.stdout = listed.stdout.replace('\n', "\0");
        }
        if listed.exit_code != 0 {
            return None;
        }
        let common_dir = common_dir.to_path_buf();
        tokio::task::spawn_blocking(move || worktree_stamp(&listed.stdout, &common_dir))
            .await
            .ok()
    }

    /// The listing an explicit refresh compares refs by. `None` forgets the last digest and
    /// counts the refs as moved, since the client reloads its list anyway.
    pub async fn read_status_refresh_refs(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Option<String> {
        let refs = self.picker_refs(cwd, cancel).await;
        if refs.is_none() {
            lock(&self.inner.poll.snapshots).remove(&cache_path(cwd));
            if let Ok(common_dir) = self.common_dir(cwd, cancel).await {
                self.inner.refs.bump(&common_dir);
            }
        }
        refs
    }

    /// The refs and worktrees of `cwd`, from `refs` when the caller has just listed them. A
    /// change bumps the refs generation. `None` also after a read that failed.
    pub async fn read_ref_snapshot(
        &self,
        cwd: &Path,
        refs: Option<String>,
        cancel: &CancellationToken,
    ) -> Option<String> {
        let common_dir = self.common_dir(cwd, cancel).await.ok()?;
        let refs = match refs {
            Some(refs) => Some(refs),
            None => self.picker_refs(cwd, cancel).await,
        };
        let worktrees = match &refs {
            Some(_) => {
                tokio::time::timeout(WORKTREES_TIMEOUT, self.worktree_stamp(&common_dir, cancel))
                    .await
                    .ok()
                    .flatten()
            }
            None => None,
        };
        let snapshot = refs
            .zip(worktrees)
            .map(|(refs, worktrees)| format!("{refs}\0{worktrees}"));
        let digest = snapshot
            .as_ref()
            .map(|snapshot| sha1_hex(&[snapshot.as_bytes()]));
        let key = cache_path(cwd);
        {
            let mut snapshots = lock(&self.inner.poll.snapshots);
            match digest {
                Some(digest) if snapshots.get(&key) == Some(&digest) => return snapshot,
                Some(digest) => snapshots.insert(key, digest),
                None => {
                    snapshots.remove(&key);
                }
            }
        }
        // Clients reload the branch list when this changes or is missing.
        self.inner.refs.bump(&common_dir);
        snapshot
    }
}
