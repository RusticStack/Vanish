//! The checkout's remotes: which repository it belongs to and which pull request belongs
//! to a branch. The core's `vanish_git::status::StatusHost` answers with these.

mod turns;

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;
use vanish_git::status::{
    ChangeRequest, ChangeRequestLookup, ChangeRequestState, FoundChangeRequest,
    SourceControlProviderInfo,
};
use vanish_git::{Git, GitCommand, GitDriver};

use crate::Providers;
use crate::error::{Error, Result};
use crate::limits::lock;
use crate::model::State;
use crate::pull::{self, PullRequest};
use crate::repo::{self, Locator};
use crate::value::list;
use vanish_git::homes;

const OPEN_TTL: Duration = Duration::from_secs(60);
const NO_OPEN_TTL: Duration = Duration::from_secs(5 * 60);
const FAILURE_BASE_TTL: Duration = Duration::from_secs(20);
const FAILURE_MAX_TTL: Duration = Duration::from_secs(15 * 60);
const HELD_BRANCHES: usize = 2_048;

/// The last answer for one branch, shown while GitHub cannot be asked.
#[derive(Debug, Default)]
pub(crate) struct Lookup {
    found: Option<PullRequest>,
    fresh_until: Option<Instant>,
    failures: u32,
    /// Why the last request failed.
    error: Option<Error>,
}

type Slot = Arc<tokio::sync::Mutex<Lookup>>;
type Lookups = HashMap<String, Slot>;

impl Lookup {
    pub(crate) fn is_fresh(&self, input: &ChangeRequestLookup<'_>) -> bool {
        let none = self.found.is_none() && self.failures == 0;
        self.fresh_until.is_some_and(|until| Instant::now() < until)
            && !(input.refresh_missing && none)
    }

    pub(crate) fn take_in(&mut self, answer: Result<Option<PullRequest>>, branch: &str) {
        let ttl = match answer {
            Ok(found) => {
                let open = found.as_ref().is_some_and(|pull| pull.state == State::Open);
                self.found = found;
                self.failures = 0;
                self.error = None;
                if open { OPEN_TTL } else { NO_OPEN_TTL }
            }
            Err(error) => {
                tracing::warn!(branch, %error, "pull request lookup failed");
                self.error = Some(error);
                self.failures = self.failures.saturating_add(1);
                FAILURE_BASE_TTL
                    .saturating_mul(1 << (self.failures - 1).min(10))
                    .min(FAILURE_MAX_TTL)
            }
        };
        self.fresh_until = Some(Instant::now() + ttl);
    }

    /// The last answer, also when it is an old one.
    fn found(&self, input: &ChangeRequestLookup<'_>) -> Option<PullRequest> {
        self.found
            .clone()
            .filter(|pull| !input.is_default_branch || pull.state == State::Open)
    }

    /// The answer, or why there is none now.
    pub(crate) fn answer(&self, input: &ChangeRequestLookup<'_>) -> Result<Option<PullRequest>> {
        match &self.error {
            Some(error) => Err(error.clone()),
            None => Ok(self.found(input)),
        }
    }
}

/// Source control for one checkout or another. Clones share the branch answers.
#[derive(Clone)]
pub struct SourceControl {
    pub(crate) providers: Providers,
    pub(crate) git: Git,
    pub(crate) driver: GitDriver,
    lookups: Arc<Mutex<Lookups>>,
    turns: Arc<turns::TurnRepositories>,
}

/// Keep the credential-free address, never the CLI's decision about an account or SSH alias.
#[derive(Clone, Default)]
struct Routes {
    gitea: Option<String>,
    github: Option<Locator>,
}

impl Routes {
    async fn resolve(&self, source: &SourceControl) -> Option<Locator> {
        if let Some(remote) = &self.gitea
            && let Some(found) = source.providers.gitea.locate(remote).await
        {
            return Some(found);
        }
        self.github.clone()
    }
}

/// The selected repository and its effective remotes for one branch lookup.
/// No URL from the Git config is kept in the branch cache.
pub struct BranchCheckout {
    pub cwd: PathBuf,
    pub repository: Locator,
    pub(crate) selection: homes::BranchSelection,
    remotes: BTreeMap<String, Option<String>>,
}

/// The branch and repository a pull request's head would be.
#[derive(Debug, Default)]
pub(crate) struct Head {
    branch: String,
    /// The head names to ask GitHub for.
    pub(crate) names: Vec<String>,
    remote: Option<String>,
    repository: Option<String>,
    owner: Option<String>,
    cross: bool,
}

/// Whether a pull request's head is this branch of this repository.
fn matches_head(pull: &PullRequest, head: &Head) -> bool {
    let lower = |value: &str| value.to_lowercase();
    let owner = head.owner.as_deref().map(lower);
    let repository = head.repository.as_deref().map(lower);
    let theirs = pull.head_repository.as_deref().map(lower);
    let their_owner = pull.head_repository_owner.as_deref().map(lower);
    let same = !head.cross && !pull.is_cross_repository;
    if repository.is_some() && theirs.is_some() && !same && repository != theirs {
        return false;
    }
    if owner.is_some() && their_owner.is_some() && owner != their_owner {
        return false;
    }
    let known = repository.is_some() || owner.is_some();
    let theirs_known = theirs.is_some() || their_owner.is_some();
    if head.cross {
        pull.is_cross_repository && (!known || theirs_known)
    } else {
        !pull.is_cross_repository || (known && theirs_known)
    }
}

/// The open pull request of the head among those with its name, or the most recently updated one.
pub(crate) fn of_head(mut found: Vec<PullRequest>, head: &Head) -> Option<PullRequest> {
    found.retain(|pull| pull.head_branch == head.branch && matches_head(pull, head));
    found.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    let open = found.iter().position(|pull| pull.state == State::Open);
    found.into_iter().nth(open.unwrap_or(0))
}

fn pull_request_worktree_branch(branch: &str) -> bool {
    let rest = branch
        .strip_prefix("vanish/pr-")
        .or_else(|| branch.strip_prefix("vanish-pr-"));
    rest.is_some_and(|rest| {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        digits > 0 && rest[digits..].starts_with(['/', '-'])
    })
}

impl SourceControl {
    #[must_use]
    pub fn new(providers: impl Into<Providers>, git: Git, driver: GitDriver) -> Self {
        Self {
            providers: providers.into(),
            git,
            driver,
            lookups: Arc::default(),
            turns: Arc::default(),
        }
    }

    /// A closed chat does not start gt just to discover a branch.
    #[must_use]
    pub fn without_gitea(&self) -> Self {
        let mut source = self.clone();
        source.providers.gitea = crate::Gitea::default();
        source
    }

    /// What `git` prints, or nothing when it fails.
    pub(crate) async fn read_git(&self, cwd: &Path, args: &[&str]) -> String {
        let command = GitCommand::new("GitHub.gitRead", cwd)
            .args(args)
            .allow_failure();
        match self.git.run(command, &CancellationToken::new()).await {
            Ok(out) if out.exit_code == 0 => out.stdout,
            _ => String::new(),
        }
    }

    /// The repository this checkout's pull requests belong to.
    pub async fn repository(&self, cwd: &Path, host_hint: Option<&str>) -> Option<Locator> {
        self.locate(cwd, host_hint).await
    }

    pub(crate) async fn locate(&self, cwd: &Path, host_hint: Option<&str>) -> Option<Locator> {
        let primary = homes::explicit_primary(&self.git, cwd, &CancellationToken::new())
            .await
            .ok()?;
        self.repository_for(cwd, primary.as_deref(), host_hint)
            .await
    }

    pub(crate) async fn checked_git(
        &self,
        cwd: &Path,
        args: &[&str],
        empty_on_missing: bool,
    ) -> Result<String> {
        let failed = || Error::failed("Git could not read this checkout.");
        let command = GitCommand::new("GitHub.gitRead", cwd)
            .args(args)
            .allow_failure();
        let out = self
            .git
            .run(command, &CancellationToken::new())
            .await
            .map_err(|_| failed())?;
        if out.stdout_truncated
            || out.stdout_invalid_utf8
            || (out.exit_code != 0
                && !(empty_on_missing && out.exit_code == 1 && out.stdout.is_empty()))
        {
            return Err(failed());
        }
        Ok(out.stdout)
    }

    pub(crate) async fn fetch_remotes(&self, cwd: &Path) -> Result<String> {
        self.checked_git(cwd, &["remote", "-v"], false).await
    }

    async fn repository_for(
        &self,
        cwd: &Path,
        primary: Option<&str>,
        host_hint: Option<&str>,
    ) -> Option<Locator> {
        let list = self.fetch_remotes(cwd).await.ok()?;
        self.repository_from_remotes(cwd, primary, host_hint, &list)
            .await
            .ok()
            .flatten()
    }

    pub(crate) async fn repository_from_remotes(
        &self,
        cwd: &Path,
        primary: Option<&str>,
        host_hint: Option<&str>,
        list: &str,
    ) -> Result<Option<Locator>> {
        let routes = self.routes(cwd, primary, host_hint, list).await?;
        Ok(routes.resolve(self).await)
    }

    /// The chosen primary always wins. Otherwise leave gh's choice among GitHub
    /// remotes alone, and recognize a Gitea origin before considering a mirror.
    async fn routes(
        &self,
        cwd: &Path,
        primary: Option<&str>,
        host_hint: Option<&str>,
        list: &str,
    ) -> Result<Routes> {
        let remotes = repo::parse_fetch_remotes(list);
        let mut routes = Routes::default();
        let selected = match primary {
            Some(name) => {
                let Some(remote) = remotes.iter().find(|(remote, _)| *remote == name) else {
                    return Err(Error::failed("The selected primary remote is missing."));
                };
                Some(remote)
            }
            None => remotes
                .iter()
                .find(|(name, _)| *name == "origin")
                .or_else(|| remotes.first()),
        };
        if let Some((name, url)) = selected {
            // A signed-in instance is stronger evidence than “github” in
            // an enterprise hostname or an SSH alias.
            if homes::host(url).is_some_and(|host| host != "github.com") {
                routes.gitea = homes::display_url(url);
            }
            if repo::api_host_for_remote(url).is_none() {
                // Do not mistake a second remote for the primary when gt is
                // missing or signed out. A gh enterprise hint is still valid.
                if primary.is_some()
                    || (host_hint.is_none() && *name == "origin" && homes::host(url).is_some())
                {
                    return Ok(routes);
                }
            } else if primary.is_some() {
                routes.github = repo::resolve_repository(
                    &format!("{name}\t{url} (fetch)"),
                    "",
                    None,
                    "github.com",
                )
                .1;
                return Ok(routes);
            }
        }
        let env = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let default_host = host_hint
            .map(str::to_owned)
            .or_else(|| env("GH_HOST"))
            .unwrap_or_else(|| "github.com".to_owned())
            .to_ascii_lowercase();
        routes.github = env("GH_REPO").and_then(|repo| repo::parse_selector(&repo, &default_host));
        if routes.github.is_none() && !remotes.is_empty() {
            let marks = self
                .checked_git(
                    cwd,
                    &["config", "--get-regexp", r"^remote\..*\.gh-resolved$"],
                    true,
                )
                .await?;
            routes.github = repo::resolve_repository(list, &marks, host_hint, &default_host).1;
        }
        Ok(routes)
    }

    pub async fn gitea_discovery(&self) -> crate::GiteaDiscovery {
        self.providers.gitea.discover().await
    }

    pub async fn mirror_error(&self, homes: &homes::Homes) -> Option<String> {
        let primary = homes.remote(homes.primary.as_deref()?)?.url.as_deref()?;
        if homes::host(primary).as_deref() == Some("github.com") {
            return None;
        }
        let mirror = homes.remote(homes.mirror.as_deref()?)?.url.as_deref()?;
        let locator = self.providers.gitea.locate(primary).await?;
        self.providers.gitea.mirror_error(&locator, mirror).await
    }

    pub async fn provider(&self, cwd: &Path) -> Option<SourceControlProviderInfo> {
        let host = self.locate(cwd, None).await?.host;
        if repo::is_gitea(&host) {
            return Some(SourceControlProviderInfo {
                kind: "gitea".to_owned(),
                name: "Gitea".to_owned(),
                base_url: host,
            });
        }
        Some(SourceControlProviderInfo {
            kind: "github".to_owned(),
            name: if host == "github.com" {
                "GitHub".to_owned()
            } else {
                "GitHub Self-Hosted".to_owned()
            },
            base_url: format!("https://{host}"),
        })
    }

    /// `StatusHost::change_request`.
    pub async fn change_request(
        &self,
        cwd: &Path,
        input: ChangeRequestLookup<'_>,
    ) -> FoundChangeRequest {
        let found = self.branch_pull_request(cwd, &input).await;
        FoundChangeRequest {
            head_sha: found.as_ref().and_then(|pull| pull.head_sha.clone()),
            change_request: found.map(|pull| ChangeRequest {
                number: pull.number,
                title: pull.title,
                url: pull.url,
                base_ref: pull.base_branch,
                head_ref: pull.head_branch,
                state: match pull.state {
                    State::Open => ChangeRequestState::Open,
                    State::Closed => ChangeRequestState::Closed,
                    State::Merged => ChangeRequestState::Merged,
                },
                is_draft: Some(pull.is_draft),
                updated_at: Some(Some(pull.updated_at)),
            }),
        }
    }

    /// The pull request of a branch. A lookup that fails answers the last one it knew, or none,
    /// and is asked again after a growing pause.
    pub async fn branch_pull_request(
        &self,
        cwd: &Path,
        input: &ChangeRequestLookup<'_>,
    ) -> Option<PullRequest> {
        // Held across the request, so that one branch is asked for once.
        let selection = homes::branch_selection(&self.git, cwd, &CancellationToken::new())
            .await
            .ok()?;
        let slot = self.slot(cwd, input, selection.revision, None);
        let mut lookup = slot.lock().await;
        if !lookup.is_fresh(input) {
            let answer = self.look(cwd, input, selection).await;
            lookup.take_in(answer, input.branch);
        }
        lookup.found(input)
    }

    /// Only the effective primary can vouch for a merge. Even gh's configured
    /// default and a same-named branch of a fork are unrelated evidence.
    async fn cleanup_primary(&self, cwd: &Path, expected: &str) -> Option<(String, Locator)> {
        let homes = homes::read(&self.git, cwd, &CancellationToken::new())
            .await
            .ok()?;
        let name = homes.primary_name()?;
        let url = homes.remote(name)?.url.as_deref()?;
        if url != expected {
            return None;
        }
        let repository = if homes::host(url)?.eq_ignore_ascii_case("github.com") {
            repo::github_primary(url)?
        } else if let Some(found) = self.providers.gitea.locate_remote(url, true).await {
            found
        } else {
            repo::github_primary(url)?
        };
        Some((name.to_owned(), repository))
    }

    /// A cleanup decision needs a fresh read and the same primary afterwards,
    /// including the mapping from SSH to an exact signed-in Gitea instance.
    pub async fn verified_branch_pull_request(
        &self,
        cwd: &Path,
        branch: &str,
        primary_url: &str,
    ) -> Option<(Locator, PullRequest)> {
        let primary = self.cleanup_primary(cwd, primary_url).await?;
        let repository = &primary.1;
        let head = Head {
            branch: branch.to_owned(),
            repository: Some(repository.name_with_owner()),
            owner: Some(repository.owner.clone()),
            ..Head::default()
        };
        let pull = of_head(self.heads(repository, branch).await.ok()?, &head)?;
        let page = pull::PullRef::from_url(&pull.url)?;
        if pull.is_cross_repository
            || page.number != pull.number
            || page.host != repository.host
            || !page
                .repository
                .eq_ignore_ascii_case(&repository.name_with_owner())
            || self.cleanup_primary(cwd, primary_url).await? != primary
        {
            return None;
        }
        Some((primary.1, pull))
    }

    /// The branch checked out in `cwd`, unless it is the repository's default one.
    pub async fn own_branch(&self, cwd: &Path) -> Option<String> {
        let head = self
            .read_git(cwd, &["symbolic-ref", "--quiet", "HEAD"])
            .await;
        let branch = head.trim().strip_prefix("refs/heads/")?.to_owned();
        let remote = homes::explicit_primary(&self.git, cwd, &CancellationToken::new())
            .await
            .ok()?
            .unwrap_or_else(|| "origin".to_owned());
        let prefix = format!("refs/remotes/{remote}/");
        let default = self
            .read_git(cwd, &["symbolic-ref", "--quiet", &format!("{prefix}HEAD")])
            .await;
        let is_default = match default.trim().strip_prefix(&prefix) {
            Some(default) => branch == default,
            None => matches!(branch.as_str(), "main" | "master"),
        };
        (!is_default).then_some(branch)
    }

    /// Where the answer for a branch is kept.
    pub(crate) fn slot(
        &self,
        cwd: &Path,
        input: &ChangeRequestLookup<'_>,
        revision: u64,
        remote: Option<&str>,
    ) -> Slot {
        // A lookup for a closed chat cannot answer for a newly opened one.
        let key = format!(
            "{}\0{revision:x}\0{}\0{}\0{}\0{}\0{}",
            cwd.display(),
            self.providers.gitea.enabled(),
            input.branch,
            remote.unwrap_or_default(),
            input.upstream_ref.unwrap_or_default(),
            input.default_branch.unwrap_or_default()
        );
        let mut lookups = lock(&self.lookups);
        if lookups.len() >= HELD_BRANCHES {
            lookups.clear();
        }
        lookups.entry(key).or_default().clone()
    }

    /// One edit can change the primary of every linked worktree. Discard
    /// short-lived results without starting network work for inactive chats.
    pub fn remotes_changed(&self) {
        lock(&self.lookups).clear();
    }

    /// Makes the next [`Self::branch_pull_request`] of this checkout ask again.
    pub fn forget_branches(&self, cwd: &Path) {
        let prefix = format!("{}\0", cwd.display());
        lock(&self.lookups).retain(|key, slot| {
            !key.starts_with(&prefix)
                || slot.try_lock().is_ok_and(|mut lookup| {
                    lookup.fresh_until = None;
                    true
                })
        });
    }

    /// The pull requests with `head` as their head branch name, newest first.
    pub(crate) async fn heads(&self, repository: &Locator, head: &str) -> Result<Vec<PullRequest>> {
        if repo::is_gitea(&repository.host) {
            return self
                .providers
                .gitea
                .list(&repository.host, &repository.name_with_owner(), Some(head))
                .await;
        }
        let query = format!(
            "query($owner:String!$name:String!$head:String!){{repository(owner:$owner name:$name){{pullRequests(headRefName:$head first:100 orderBy:{{field:CREATED_AT direction:DESC}}){{nodes{{...Pull}}}}}}}}{}",
            pull::FIELDS
        );
        let variables = serde_json::json!({
            "owner": repository.owner, "name": repository.name, "head": head,
        });
        let (data, errors) = self
            .providers
            .github
            .graphql(&repository.host, &query, variables)
            .await?;
        if !errors.is_empty() {
            return Err(crate::api::answer_error(&repository.host, &errors));
        }
        let found = data
            .get("repository")
            .filter(|found| !found.is_null())
            .ok_or(Error::Read {
                operation: "pull request list",
            })?;
        let name = repository.name_with_owner();
        Ok(list(&found["pullRequests"], "nodes")
            .map(|raw| pull::decode(&repository.host, &name, raw))
            .collect())
    }

    /// # Errors
    /// A broken primary selection or remote listing must not clear a known branch.
    pub async fn branch_checkout(&self, cwd: &Path) -> Result<Option<BranchCheckout>> {
        let selection = homes::branch_selection(&self.git, cwd, &CancellationToken::new())
            .await
            .map_err(|error| Error::failed(error.to_string()))?;
        self.resolve_checkout(cwd, selection).await
    }

    async fn resolve_checkout(
        &self,
        cwd: &Path,
        mut selection: homes::BranchSelection,
    ) -> Result<Option<BranchCheckout>> {
        let list = self.fetch_remotes(cwd).await?;
        let Some(repository) = self
            .repository_from_remotes(cwd, selection.primary.as_deref(), None, &list)
            .await?
        else {
            return Ok(None);
        };
        let mut revision = DefaultHasher::new();
        selection.revision.hash(&mut revision);
        list.hash(&mut revision);
        (&repository.host, &repository.owner, &repository.name).hash(&mut revision);
        selection.revision = revision.finish();
        let remotes = repo::parse_fetch_remotes(&list)
            .into_iter()
            .map(|(name, url)| (name.to_owned(), homes::display_url(url)))
            .collect();
        Ok(Some(BranchCheckout {
            cwd: cwd.to_owned(),
            repository,
            selection,
            remotes,
        }))
    }

    /// The head and its owner, using the same primary as the branch cache key.
    pub(crate) async fn asked_head(
        &self,
        checkout: &BranchCheckout,
        input: &ChangeRequestLookup<'_>,
        upstream_remote: Option<&str>,
    ) -> Option<Head> {
        let (mut head, lookup) = self.lookup_head(checkout, input, upstream_remote).await;
        if !lookup
            || ((input.upstream_ref.is_none() || head.remote.is_none())
                && self.unpublished(checkout, input.branch, &head).await)
        {
            return None;
        }
        let repository = &checkout.repository;
        let primary = checkout.selection.primary.as_deref();
        if primary.is_some() || repo::is_gitea(&repository.host) {
            // A mirror or a base path is not a fork. A named pull-request
            // worktree still follows the fork's actual head.
            if !pull_request_worktree_branch(input.branch) {
                if let Some(name) = primary
                    && head.remote.as_deref() != Some(name)
                {
                    head.branch = input.branch.to_owned();
                    head.names = vec![head.branch.clone()];
                }
                head.cross = false;
                head.repository = Some(repository.name_with_owner());
                head.owner = Some(repository.owner.clone());
            }
        }
        Some(head)
    }

    async fn look(
        &self,
        cwd: &Path,
        input: &ChangeRequestLookup<'_>,
        selection: homes::BranchSelection,
    ) -> Result<Option<PullRequest>> {
        let Some(checkout) = self.resolve_checkout(cwd, selection).await? else {
            return Ok(None);
        };
        let Some(head) = self.asked_head(&checkout, input, None).await else {
            return Ok(None);
        };
        let mut found: Vec<PullRequest> = Vec::new();
        for name in &head.names {
            found.extend(self.heads(&checkout.repository, name).await?);
        }
        Ok(of_head(found, &head))
    }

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

    fn remote_repository(url: &str) -> Option<String> {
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
    }

    async fn head_of(
        &self,
        checkout: &BranchCheckout,
        branch: &str,
        upstream_ref: Option<&str>,
        named_remote: Option<&str>,
    ) -> Head {
        let cwd = &checkout.cwd;
        let branch_remote = match named_remote {
            Some(remote) => Some(remote.to_owned()),
            None => self.config(cwd, &format!("branch.{branch}.remote")).await,
        };
        let local_upstream = branch_remote.as_deref() == Some(".");
        let remote = branch_remote.filter(|remote| remote != ".");
        let from_upstream = match upstream_ref {
            Some(upstream) if !local_upstream => {
                let merge = if upstream.starts_with("refs/remotes/") {
                    self.config(cwd, &format!("branch.{branch}.merge")).await
                } else {
                    None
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
            _ => String::new(),
        };
        let head_branch = if from_upstream.is_empty() {
            branch.to_owned()
        } else {
            from_upstream.clone()
        };
        let address = |name: &str| checkout.remotes.get(name).and_then(Option::as_deref);
        let url = remote.as_deref().and_then(address);
        let repository = url.and_then(Self::remote_repository);
        let origin = address("origin").and_then(Self::remote_repository);
        let not_origin = remote.as_deref().is_some_and(|remote| remote != "origin");
        let targets_remote = match (url, &repository) {
            (Some(url), Some(name)) if repo::api_host_for_remote(url).is_some() => checkout
                .repository
                .name_with_owner()
                .eq_ignore_ascii_case(name),
            _ => true,
        };
        let only_remote = not_origin
            && !checkout.remotes.contains_key("origin")
            && checkout.remotes.len() == 1
            && targets_remote;
        let cross = !targets_remote
            || match (&repository, &origin) {
                (Some(theirs), Some(origin)) => !theirs.eq_ignore_ascii_case(origin),
                _ => not_origin && !only_remote && repository.is_some(),
            };
        let owner = repository
            .as_deref()
            .and_then(|name| name.split_once('/'))
            .map(|(owner, _)| owner.to_owned());
        let mut names = vec![branch.to_owned()];
        if head_branch != branch {
            names.push(head_branch.clone());
        }
        Head {
            branch: head_branch,
            names,
            remote,
            repository,
            owner,
            cross,
        }
    }

    /// The remote that already holds a branch nothing tracks.
    async fn published_remote(&self, checkout: &BranchCheckout, branch: &str) -> Option<String> {
        let cwd = &checkout.cwd;
        let names = &checkout.remotes;
        let local = format!("refs/heads/{branch}");
        let mut args = vec![
            "for-each-ref".to_owned(),
            "--format=%(refname)%00%(objectname)".to_owned(),
            local.clone(),
        ];
        args.extend(
            names
                .keys()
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
            .keys()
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
        checkout: &BranchCheckout,
        branch: &str,
        preferred: Option<&str>,
    ) -> Option<String> {
        let cwd = &checkout.cwd;
        let refs = self
            .lines(
                cwd,
                &["for-each-ref", "--format=%(refname)", "refs/remotes"],
            )
            .await;
        let matching: Vec<&String> = checkout
            .remotes
            .keys()
            .filter(|name| refs.contains(&format!("refs/remotes/{name}/{branch}")))
            .collect();
        preferred
            .and_then(|wanted| matching.iter().find(|name| name.as_str() == wanted))
            .or_else(|| matching.iter().find(|name| name.as_str() == "origin"))
            .or_else(|| matching.first())
            .map(|name| (*name).clone())
    }

    /// The head to look up, and `false` when the branch cannot have a pull request of its own.
    async fn lookup_head(
        &self,
        checkout: &BranchCheckout,
        input: &ChangeRequestLookup<'_>,
        upstream_remote: Option<&str>,
    ) -> (Head, bool) {
        let cwd = &checkout.cwd;
        let branch = input.branch;
        let head = self
            .head_of(checkout, branch, input.upstream_ref, upstream_remote)
            .await;
        if (input.upstream_ref.is_none() || head.remote.is_none())
            && let Some(remote) = self.published_remote(checkout, branch).await
            && head.remote.as_deref() != Some(remote.as_str())
        {
            return (
                self.head_of(checkout, branch, None, Some(&remote)).await,
                true,
            );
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
            .tracking_remote(checkout, branch, head.remote.as_deref())
            .await
        {
            Some(remote) => (
                self.head_of(checkout, branch, None, Some(&remote)).await,
                true,
            ),
            None => (head, false),
        }
    }

    /// Whether nothing of this branch was ever pushed, so GitHub need not be asked.
    async fn unpublished(&self, checkout: &BranchCheckout, branch: &str, head: &Head) -> bool {
        let cwd = &checkout.cwd;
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
            .tracking_remote(checkout, &head.branch, None)
            .await
            .is_none()
    }
}
