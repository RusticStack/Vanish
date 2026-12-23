//! Which pull request belongs to a branch, and opening one for it.

use std::convert::Infallible;
use std::path::Path;
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use vanish_git::GitCommand;

use super::provider::PullRecord;
use super::remotes;
use super::{Failed, Result, SourceControl, SourceError};
use crate::cache::lock;
use crate::model::{ListState, State};

const OPEN_TTL: Duration = Duration::from_secs(60);
const NO_OPEN_TTL: Duration = Duration::from_secs(5 * 60);
const FAILURE_BASE_TTL: Duration = Duration::from_secs(20);
const FAILURE_MAX_TTL: Duration = Duration::from_secs(15 * 60);
/// GitHub matches bare heads, so a full page is read to tell forks apart by owner.
const HEAD_PAGE: usize = 100;

/// The answer of one branch lookup, kept by checkout, branch, upstream and default branch.
#[derive(Debug, Clone)]
pub(super) struct Looked {
    found: Result<Option<PullRecord>, SourceError>,
}

/// What status knows of the branch it asks about.
#[derive(Debug, Clone)]
pub struct BranchLookup<'a> {
    pub branch: &'a str,
    pub upstream_ref: Option<&'a str>,
    pub default_branch: Option<&'a str>,
    pub is_default_branch: bool,
    /// Ask again when the last answer was that there is none.
    pub refresh_missing: bool,
}

/// The branch and repository a pull request's head would be.
#[derive(Debug, Clone, Default)]
pub(super) struct Head {
    pub(super) branch: String,
    selectors: Vec<String>,
    /// What a new pull request names as its head.
    preferred: String,
    remote: Option<String>,
    repository: Option<String>,
    owner: Option<String>,
    cross: bool,
}

/// What [`SourceControl::open_pull_request`] is told about the checkout.
#[derive(Debug, Clone)]
pub struct OpenRequest<'a> {
    pub cwd: &'a Path,
    pub branch: &'a str,
    pub upstream_ref: Option<&'a str>,
    pub has_upstream: bool,
    pub ahead_count: u64,
    /// The remote and `remote/branch` a push just went to.
    pub pushed_to: Option<(&'a str, &'a str)>,
    pub base: Option<&'a str>,
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenOutcome {
    Existing(PullRecord),
    Created {
        /// `None` when GitHub's answer could not be read and no lookup found it.
        record: Option<PullRecord>,
        base: String,
        head: String,
        title: String,
    },
}

fn push_unique(values: &mut Vec<String>, value: Option<&str>) {
    let value = value.unwrap_or_default().trim();
    if !value.is_empty() && !values.iter().any(|held| held == value) {
        values.push(value.to_owned());
    }
}

/// Whether a pull request's head is this branch of this repository.
#[must_use]
pub fn matches_head(
    pull: &PullRecord,
    branch: &str,
    repository: Option<&str>,
    owner: Option<&str>,
    cross: bool,
) -> bool {
    if pull.head_ref_name != branch {
        return false;
    }
    let lower = |value: &str| value.trim().to_lowercase();
    let owner_of = |name: &String| name.split_once('/').map(|(owner, _)| owner.to_owned());
    let repository = repository.map(lower).filter(|v| !v.is_empty());
    let owner = owner
        .map(lower)
        .filter(|v| !v.is_empty())
        .or_else(|| repository.as_ref().and_then(owner_of));
    let theirs = pull
        .head_repository_name_with_owner
        .as_deref()
        .map(lower)
        .filter(|v| !v.is_empty());
    let their_owner = pull
        .head_repository_owner_login
        .as_deref()
        .map(lower)
        .filter(|v| !v.is_empty())
        .or_else(|| theirs.as_ref().and_then(owner_of));
    let same = !cross && pull.is_cross_repository == Some(false);
    if repository.is_some() && theirs.is_some() && !same && repository != theirs {
        return false;
    }
    if owner.is_some() && their_owner.is_some() && owner != their_owner {
        return false;
    }
    let known = repository.is_some() || owner.is_some();
    let theirs_known = theirs.is_some() || their_owner.is_some();
    if cross {
        pull.is_cross_repository != Some(false) && (!known || theirs_known)
    } else {
        pull.is_cross_repository != Some(true) || (known && theirs_known)
    }
}

impl Head {
    fn matches(&self, pull: &PullRecord) -> bool {
        matches_head(
            pull,
            &self.branch,
            self.repository.as_deref(),
            self.owner.as_deref(),
            self.cross,
        )
    }
}

fn pull_request_worktree_branch(branch: &str) -> bool {
    let rest = branch
        .strip_prefix("t3code/pr-")
        .or_else(|| branch.strip_prefix("t3code-pr-"));
    rest.is_some_and(|rest| {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        digits > 0 && rest[digits..].starts_with(['/', '-'])
    })
}

impl SourceControl {
    async fn config(&self, cwd: &Path, key: &str) -> Option<String> {
        self.driver
            .read_config_value(cwd, key, &CancellationToken::new())
            .await
            .ok()
            .flatten()
    }

    async fn lines(&self, cwd: &Path, args: &[&str]) -> Vec<String> {
        self.read_git(cwd, args)
            .await
            .lines()
            .map(|line| line.trim().to_owned())
            .filter(|line| !line.is_empty())
            .collect()
    }

    /// The URL and `owner/name` a remote names.
    async fn remote_repository(
        &self,
        cwd: &Path,
        remote: Option<&str>,
    ) -> (Option<String>, Option<String>) {
        let Some(remote) = remote else {
            return (None, None);
        };
        let url = self.config(cwd, &format!("remote.{remote}.url")).await;
        let name = url.as_deref().and_then(|url| {
            let normalized = vanish_git::remote_url::normalize_git_remote_url(url);
            let (_, path) = normalized.split_once('/')?;
            // The key is lower-cased; the URL keeps the owner's spelling.
            let trimmed = url.trim_end_matches('/');
            let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
            trimmed
                .len()
                .checked_sub(path.len())
                .and_then(|at| trimmed.get(at..))
                .filter(|own| own.eq_ignore_ascii_case(path))
                .map(str::to_owned)
                .or_else(|| Some(path.to_owned()))
        });
        (url, name)
    }

    /// Whether a pull request opened here would land in the remote's repository.
    async fn targets_remote(&self, cwd: &Path, url: Option<&str>, name: Option<&str>) -> bool {
        match (url, name) {
            (Some(url), Some(name)) if remotes::api_host_for_remote(url).is_some() => {
                self.creates_in(cwd, name).await
            }
            _ => true,
        }
    }

    async fn head_of(
        &self,
        cwd: &Path,
        branch: &str,
        upstream_ref: Option<&str>,
        named_remote: Option<&str>,
    ) -> Head {
        let branch_remote = match named_remote {
            Some(remote) => Some(remote.to_owned()),
            None => self.config(cwd, &format!("branch.{branch}.remote")).await,
        };
        let local_upstream = branch_remote.as_deref() == Some(".");
        let remote = branch_remote.filter(|remote| remote != ".");
        let from_upstream = match upstream_ref {
            Some(upstream) if !local_upstream => match named_remote {
                Some(named) => upstream
                    .get(named.len() + 1..)
                    .unwrap_or_default()
                    .to_owned(),
                None => {
                    let merge = match upstream.starts_with("refs/remotes/") {
                        true => self.config(cwd, &format!("branch.{branch}.merge")).await,
                        false => None,
                    };
                    let short = upstream.strip_prefix("refs/remotes/").unwrap_or(upstream);
                    let known = remote
                        .as_deref()
                        .and_then(|remote| short.strip_prefix(remote)?.strip_prefix('/'));
                    merge
                        .and_then(|merge| merge.strip_prefix("refs/heads/").map(str::to_owned))
                        .unwrap_or_else(|| {
                            known
                                .or_else(|| short.split_once('/').map(|(_, rest)| rest))
                                .unwrap_or(short)
                                .to_owned()
                        })
                }
            },
            _ => String::new(),
        };
        let head_branch = if from_upstream.is_empty() {
            branch.to_owned()
        } else {
            from_upstream.clone()
        };
        let (url, repository) = self.remote_repository(cwd, remote.as_deref()).await;
        let (origin_url, origin) = match remote.as_deref() {
            Some("origin") => (url.clone(), repository.clone()),
            _ => self.remote_repository(cwd, Some("origin")).await,
        };
        let not_origin = remote.as_deref().is_some_and(|remote| remote != "origin");
        let only_remote = not_origin
            && origin_url.is_none()
            && self.lines(cwd, &["remote"]).await.len() == 1
            && self
                .targets_remote(cwd, url.as_deref(), repository.as_deref())
                .await;
        let foreign = not_origin && !only_remote;
        let mut cross = match (&repository, &origin) {
            (Some(theirs), Some(origin)) => !theirs.eq_ignore_ascii_case(origin),
            _ => foreign && repository.is_some(),
        };
        if !cross && remote.is_some() && !only_remote && repository.is_some() {
            cross = !self
                .targets_remote(cwd, url.as_deref(), repository.as_deref())
                .await;
        }
        let owner = repository
            .as_deref()
            .and_then(|name| name.split_once('/'))
            .map(|(owner, _)| owner.to_owned());
        let owned = owner
            .as_deref()
            .map(|owner| format!("{owner}:{head_branch}"));
        let aliased = remote
            .as_deref()
            .map(|remote| format!("{remote}:{head_branch}"));
        let probe_owned = cross || foreign;
        let mut selectors = Vec::new();
        if cross && probe_owned {
            push_unique(&mut selectors, owned.as_deref());
            push_unique(&mut selectors, aliased.as_deref());
        }
        if from_upstream.is_empty() || head_branch == branch {
            push_unique(&mut selectors, Some(branch));
        }
        if head_branch != branch {
            push_unique(&mut selectors, Some(&head_branch));
        }
        if !cross && probe_owned {
            push_unique(&mut selectors, owned.as_deref());
            push_unique(&mut selectors, aliased.as_deref());
        }
        Head {
            preferred: owned
                .filter(|_| cross)
                .unwrap_or_else(|| head_branch.clone()),
            branch: head_branch,
            selectors,
            remote,
            repository,
            owner,
            cross,
        }
    }

    /// The remote that already holds a branch nothing tracks.
    async fn published_remote(&self, cwd: &Path, branch: &str) -> Option<String> {
        let names = self.lines(cwd, &["remote"]).await;
        let local = format!("refs/heads/{branch}");
        let mut args = vec![
            "for-each-ref".to_owned(),
            "--format=%(refname)%00%(objectname)".to_owned(),
            local.clone(),
        ];
        args.extend(
            names
                .iter()
                .map(|name| format!("refs/remotes/{name}/{branch}")),
        );
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let refs = self.lines(cwd, &args).await;
        let oid = |wanted: &str| {
            refs.iter()
                .filter_map(|line| line.split_once('\0'))
                .find(|(name, _)| *name == wanted)
                .map(|(_, oid)| oid.to_owned())
        };
        let local_oid = oid(&local)?;
        let held: Vec<(&String, String)> = names
            .iter()
            .filter_map(|name| Some((name, oid(&format!("refs/remotes/{name}/{branch}"))?)))
            .collect();
        let exact: Vec<_> = held.iter().filter(|(_, oid)| *oid == local_oid).collect();
        match exact.as_slice() {
            [(name, _)] => return Some((*name).clone()),
            [] => {}
            _ => return None,
        }
        let mut ancestors = Vec::new();
        for (name, oid) in &held {
            let command = GitCommand::new("GitManager.findPublishedBranchRemote.ancestor", cwd)
                .args(["merge-base", "--is-ancestor", oid, &local_oid])
                .allow_failure()
                .timeout(Duration::from_secs(5));
            match self.git.run(command, &CancellationToken::new()).await {
                Ok(out) if out.exit_code == 0 => ancestors.push((*name).clone()),
                Ok(out) if out.exit_code == 1 => {}
                _ => return None,
            }
        }
        match ancestors.as_slice() {
            [name] => Some(name.clone()),
            _ => None,
        }
    }

    async fn tracking_remote(
        &self,
        cwd: &Path,
        branch: &str,
        preferred: Option<&str>,
    ) -> Option<String> {
        let names = self.lines(cwd, &["remote"]).await;
        let refs = self
            .lines(
                cwd,
                &["for-each-ref", "--format=%(refname)", "refs/remotes"],
            )
            .await;
        let matching: Vec<&String> = names
            .iter()
            .filter(|name| refs.contains(&format!("refs/remotes/{name}/{branch}")))
            .collect();
        preferred
            .and_then(|wanted| matching.iter().find(|name| name.as_str() == wanted))
            .or_else(|| matching.iter().find(|name| name.as_str() == "origin"))
            .or_else(|| matching.first())
            .map(|name| (*name).clone())
    }

    /// The head to look up, and `false` when the branch cannot have a pull request of its own.
    async fn lookup_head(&self, cwd: &Path, input: &BranchLookup<'_>) -> (Head, bool) {
        let branch = input.branch;
        let head = self.head_of(cwd, branch, input.upstream_ref, None).await;
        if (input.upstream_ref.is_none() || head.remote.is_none())
            && let Some(remote) = self.published_remote(cwd, branch).await
            && head.remote.as_deref() != Some(remote.as_str())
        {
            return (self.head_of(cwd, branch, None, Some(&remote)).await, true);
        }
        let worktree = pull_request_worktree_branch(branch);
        let fork = head.cross && (head.remote.as_deref() != Some("origin") || worktree);
        if head.branch == branch || fork {
            return (head, true);
        }
        let upstream = input.upstream_ref.unwrap_or_default();
        let own = worktree
            || branch == head.branch
            || (branch
                .strip_suffix(&head.branch)
                .is_some_and(|r| r.ends_with('/'))
                && upstream
                    .strip_suffix(branch)
                    .is_some_and(|r| r.ends_with('/')));
        let upstream_is_base = !own
            || input.default_branch == Some(head.branch.as_str())
            || (input.default_branch.is_none()
                && matches!(head.branch.as_str(), "main" | "master"))
            || self
                .driver
                .read_branch_base(cwd, branch, &CancellationToken::new())
                .await
                .ok()
                .flatten()
                .is_some_and(|base| base == head.branch);
        if !upstream_is_base {
            return (head, true);
        }
        match self
            .tracking_remote(cwd, branch, head.remote.as_deref())
            .await
        {
            Some(remote) => (self.head_of(cwd, branch, None, Some(&remote)).await, true),
            None => (head, false),
        }
    }

    /// Whether nothing of this branch was ever pushed, so GitHub need not be asked.
    async fn unpublished(&self, cwd: &Path, branch: &str, head: &Head) -> bool {
        let configured = self.config(cwd, &format!("branch.{branch}.remote")).await;
        let merge = self.config(cwd, &format!("branch.{branch}.merge")).await;
        if configured.is_some_and(|remote| remote != ".") && merge.is_some() {
            return false;
        }
        let any = !self
            .lines(
                cwd,
                &[
                    "for-each-ref",
                    "--count=1",
                    "--format=%(refname)",
                    "refs/remotes",
                ],
            )
            .await
            .is_empty();
        any && self
            .tracking_remote(cwd, &head.branch, None)
            .await
            .is_none()
    }

    async fn find_open(
        &self,
        cwd: &Path,
        head: &Head,
        owner_selector: Option<&str>,
        base: Option<&str>,
    ) -> Result<Option<PullRecord>, Failed> {
        let selectors: Vec<&str> = match owner_selector {
            Some(selector) => vec![selector],
            None => head
                .selectors
                .iter()
                .map(String::as_str)
                .filter(|selector| !selector.contains(':'))
                .collect(),
        };
        for selector in selectors {
            let rows = self
                .by_head(cwd, selector, ListState::Open, HEAD_PAGE, None)
                .await?;
            let found = rows.into_iter().find(|pull| {
                head.matches(pull) && base.is_none_or(|base| pull.base_ref_name == base)
            });
            if let Some(mut found) = found {
                found.state = State::Open;
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// The open pull request of the head, or the most recently updated one.
    async fn latest(
        &self,
        cwd: &Path,
        head: &Head,
        default_branch: Option<&str>,
    ) -> Result<Option<PullRecord>, Failed> {
        let owned = head
            .owner
            .as_deref()
            .filter(|_| default_branch == Some(head.branch.as_str()))
            .map(|owner| format!("{owner}:{}", head.branch));
        let selectors: Vec<&str> = match &owned {
            Some(selector) => vec![selector],
            None => head
                .selectors
                .iter()
                .map(String::as_str)
                .filter(|selector| !selector.contains(':'))
                .collect(),
        };
        let mut found: Vec<PullRecord> = Vec::new();
        let mut full = false;
        for selector in selectors {
            let rows = self
                .by_head(cwd, selector, ListState::All, HEAD_PAGE, None)
                .await?;
            full |= rows.len() >= HEAD_PAGE;
            for pull in rows.into_iter().filter(|pull| head.matches(pull)) {
                found.retain(|held| held.number != pull.number);
                found.push(pull);
            }
        }
        found.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
        if let Some(open) = found.iter().find(|pull| pull.state == State::Open) {
            return Ok(Some(open.clone()));
        }
        if full {
            let owner = head
                .owner
                .as_deref()
                .map(|owner| format!("{owner}:{}", head.branch));
            if let Some(open) = self.find_open(cwd, head, owner.as_deref(), None).await? {
                return Ok(Some(open));
            }
        }
        Ok(found.into_iter().next())
    }

    async fn look(
        &self,
        cwd: &Path,
        input: &BranchLookup<'_>,
    ) -> Result<Option<PullRecord>, Failed> {
        let (head, lookup) = self.lookup_head(cwd, input).await;
        if !lookup
            || ((input.upstream_ref.is_none() || head.remote.is_none())
                && self.unpublished(cwd, input.branch, &head).await)
        {
            return Ok(None);
        }
        self.latest(cwd, &head, input.default_branch).await
    }

    /// The pull request status shows for a branch. A lookup that fails answers the last one it
    /// knew, or none, and is asked again after a growing pause.
    pub async fn branch_pull_request(
        &self,
        cwd: &Path,
        input: &BranchLookup<'_>,
    ) -> Option<PullRecord> {
        let key = format!(
            "{}\0{}\0{}\0{}",
            cwd.display(),
            input.branch,
            input.upstream_ref.unwrap_or_default(),
            input.default_branch.unwrap_or_default()
        );
        if input.refresh_missing
            && matches!(
                self.shared.lookups.peek(&key),
                Some(Looked { found: Ok(None) })
            )
        {
            self.shared.lookups.forget(|held| *held == key);
        }
        let looked = self
            .shared
            .lookups
            .get(
                &key,
                |looked: &Looked| match &looked.found {
                    Ok(found) => {
                        lock(&self.shared.failures).remove(&key);
                        if found.as_ref().is_some_and(|pull| pull.state == State::Open) {
                            OPEN_TTL
                        } else {
                            NO_OPEN_TTL
                        }
                    }
                    Err(_) => {
                        let mut failures = lock(&self.shared.failures);
                        if failures.len() >= 2_048 {
                            failures.clear();
                        }
                        let streak = failures.entry(key.clone()).or_insert(0);
                        *streak = streak.saturating_add(1);
                        FAILURE_BASE_TTL
                            .saturating_mul(1 << (*streak - 1).min(10))
                            .min(FAILURE_MAX_TTL)
                    }
                },
                async {
                    Ok::<_, Infallible>(Looked {
                        found: self
                            .look(cwd, input)
                            .await
                            .map_err(Failed::during("listChangeRequests")),
                    })
                },
            )
            .await;
        let Ok(looked) = looked;
        match looked.found {
            Ok(found) => {
                let found =
                    found.filter(|pull| !input.is_default_branch || pull.state == State::Open);
                lock(&self.shared.known).put(key, found.clone());
                found
            }
            Err(error) => {
                tracing::warn!(branch = input.branch, %error, "pull request lookup failed");
                lock(&self.shared.known).get(&key).flatten()
            }
        }
    }

    /// Makes the next [`Self::branch_pull_request`] ask GitHub again.
    pub fn forget_branches(&self, cwd: &Path) {
        let prefix = format!("{}\0", cwd.display());
        self.shared.lookups.forget(|key| key.starts_with(&prefix));
    }

    async fn base_branch(
        &self,
        cwd: &Path,
        request: &OpenRequest<'_>,
        head: &Head,
    ) -> (String, String) {
        let cancel = CancellationToken::new();
        let branch = request.branch;
        let both = |name: String| (name.clone(), name);
        let resolved = async |name: &str| {
            self.driver
                .resolve_branch_base(cwd, name, &cancel)
                .await
                .ok()
                .flatten()
        };
        if let Some(configured) = self
            .config(cwd, &format!("branch.{branch}.t3-merge-base-ref"))
            .await
            .filter(|r| r.starts_with("refs/heads/") || r.starts_with("refs/remotes/"))
            && let Some(base) = resolved(&configured).await
        {
            return (base.branch_name, configured);
        }
        if let Ok(Some(configured)) = self.driver.read_branch_base(cwd, branch, &cancel).await
            && let Some(base) = resolved(&configured).await
        {
            return (base.branch_name, base.base_ref);
        }
        if let Some(upstream) = request.upstream_ref
            && !head.cross
        {
            let prefix = head.remote.as_deref().unwrap_or("origin");
            let name = upstream
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_prefix('/'))
                .unwrap_or(upstream);
            if !name.is_empty() && name != branch {
                return both(name.to_owned());
            }
        }
        if let Ok(Some(name)) = self.default_branch(cwd).await {
            return both(name);
        }
        if let Ok(remote) = self.driver.resolve_primary_remote_name(cwd, &cancel).await
            && let Ok(Some(name)) = self
                .driver
                .resolve_default_branch_name(cwd, &remote, &cancel)
                .await
        {
            return both(name);
        }
        both("main".to_owned())
    }

    /// Before an upstream exists, the pushed commit has to be the one GitHub holds.
    async fn verify_published(
        &self,
        cwd: &Path,
        branch: &str,
        target: Option<(String, String)>,
    ) -> Result<(String, String), Failed> {
        const NOT_PUSHED: &str = "Current branch has not been pushed. Push before creating a PR.";
        let Some((remote, remote_branch)) = target else {
            return Err(Failed::new(NOT_PUSHED));
        };
        let cancel = CancellationToken::new();
        let remote_ref = format!("refs/heads/{remote_branch}");
        let commit = self
            .driver
            .resolve_commit(cwd, &format!("refs/heads/{branch}"), &cancel)
            .await
            .map_err(|error| Failed::new(error.to_string()))?;
        let command = GitCommand::new("GitManager.verifyPublishedPrHead", cwd)
            .args([
                "ls-remote",
                "--refs",
                "--exit-code",
                "--",
                &remote,
                &remote_ref,
            ])
            .allow_failure()
            .timeout(Duration::from_secs(20));
        let unverified = || Failed::new("Could not verify the remote branch for the pull request.");
        let out = self
            .git
            .run(command, &cancel)
            .await
            .map_err(|_| unverified())?;
        if out.stdout_truncated || !matches!(out.exit_code, 0 | 2) {
            return Err(unverified());
        }
        let published = out
            .stdout
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find(|(_, name)| *name == remote_ref)
            .map(|(oid, _)| oid);
        match published {
            Some(oid) if oid == commit => {
                let upstream = format!("{remote}/{remote_branch}");
                Ok((remote, upstream))
            }
            Some(_) => Err(Failed::new(
                "The remote branch points to a different commit. Push before opening the pull request.",
            )),
            None => Err(Failed::new(NOT_PUSHED)),
        }
    }

    /// The pull request step of a commit-and-push: the branch's open one, or a new one whose
    /// title and body `content` writes from the base branch, the base ref and the head branch.
    pub async fn open_pull_request(
        &self,
        request: &OpenRequest<'_>,
        content: impl AsyncFnOnce(&str, &str, &str) -> Result<(String, String)>,
        cancel: &CancellationToken,
    ) -> Result<OpenOutcome> {
        let during = Failed::during("runPrStep");
        let (cwd, branch) = (request.cwd, request.branch);
        let pushed_to = if request.has_upstream {
            request
                .pushed_to
                .map(|(remote, upstream)| (remote.to_owned(), upstream.to_owned()))
        } else {
            let target = match request.pushed_to {
                Some((remote, upstream)) => Some((
                    remote.to_owned(),
                    upstream
                        .get(remote.len() + 1..)
                        .unwrap_or_default()
                        .to_owned(),
                )),
                None => self
                    .commits
                    .resolve_push_target(cwd, branch, false, cancel)
                    .await
                    .map_err(|error| during(Failed::new(error.detail())))?
                    .map(|target| (target.remote_name, target.branch_name)),
            };
            Some(
                self.verify_published(cwd, branch, target)
                    .await
                    .map_err(&during)?,
            )
        };
        let head = match &pushed_to {
            Some((remote, upstream)) => {
                self.head_of(cwd, branch, Some(upstream), Some(remote))
                    .await
            }
            None => self.head_of(cwd, branch, request.upstream_ref, None).await,
        };
        let existing = self
            .find_open(cwd, &head, None, request.base)
            .await
            .map_err(&during)?;
        if let Some(existing) = existing {
            return Ok(OpenOutcome::Existing(existing));
        }
        if request.has_upstream && request.pushed_to.is_none() && request.ahead_count > 0 {
            return Err(during(Failed::new(format!(
                "The branch has {} unpushed commit{}. Push before opening the PR.",
                request.ahead_count,
                if request.ahead_count == 1 { "" } else { "s" }
            ))));
        }
        let (base, base_ref) = match request.base {
            Some(base) => (base.to_owned(), base.to_owned()),
            None => self.base_branch(cwd, request, &head).await,
        };
        let (title, body) = content(&base, &base_ref, &head.branch).await?;
        let mut record = self
            .create_pull_request(cwd, &base, &head.preferred, &title, &body, request.draft)
            .await?;
        if record.is_none() {
            record = self
                .find_open(cwd, &head, None, Some(&base))
                .await
                .ok()
                .flatten();
        }
        self.forget_branches(cwd);
        Ok(OpenOutcome::Created {
            record,
            base,
            head: head.branch,
            title,
        })
    }
}
