//! Pull requests by branch or number, checking one out, and creating pull requests and
//! repositories.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;
use vanish_git::branches::SwitchRefInput;
use vanish_git::{DriverError, GitCommand};

use super::remotes::{self, Locator, Reference};
use super::{Failed, PULL_REQUEST_NOT_FOUND, Result, SourceControl, SourceError};
use crate::api::{Method, Rest, is_interactive};
use crate::cache::lock;
use crate::model::{ListState, State};
use crate::value::*;

const OWNER_HEAD_SCAN_LIMIT: usize = 100;
const HEAD_BATCH: (Duration, usize) = (Duration::from_millis(50), 50);
const BACKGROUND_HEAD_BATCH: (Duration, usize) = (Duration::from_millis(500), 25);

/// A pull request as status and checkout read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRecord {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub base_ref_name: String,
    pub head_ref_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    pub state: State,
    pub is_draft: bool,
    pub closed_at: Option<String>,
    pub merged_at: Option<String>,
    pub updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_cross_repository: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_repository_name_with_owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_repository_owner_login: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneUrls {
    pub name_with_owner: String,
    pub url: String,
    pub ssh_url: String,
}

/// A GraphQL `PullRequest` node; `None` when a field a pull request always has is missing.
fn record(node: &Value) -> Option<PullRecord> {
    let merged_at = trimmed(node, "mergedAt");
    let state = if merged_at.is_some() || text(node, "state") == "MERGED" {
        State::Merged
    } else if text(node, "state") == "CLOSED" {
        State::Closed
    } else {
        State::Open
    };
    let head = object(node, "headRepository");
    let owner = object(node, "headRepositoryOwner").and_then(|owner| trimmed(owner, "login"));
    let name_with_owner = head.and_then(|head| {
        trimmed(head, "nameWithOwner")
            .or_else(|| Some(format!("{}/{}", owner.as_deref()?, trimmed(head, "name")?)))
    });
    Some(PullRecord {
        number: Some(count(node, "number")).filter(|number| *number >= 1)?,
        title: trimmed(node, "title")?,
        url: trimmed(node, "url")?,
        base_ref_name: trimmed(node, "baseRefName")?,
        head_ref_name: trimmed(node, "headRefName")?,
        head_sha: trimmed(node, "headRefOid"),
        state,
        is_draft: flag(node, "isDraft"),
        closed_at: trimmed(node, "closedAt"),
        merged_at,
        updated_at: Some(trimmed(node, "updatedAt")?),
        is_cross_repository: node.get("isCrossRepository").and_then(Value::as_bool),
        head_repository_owner_login: owner
            .or_else(|| Some(name_with_owner.as_deref()?.split_once('/')?.0.to_owned())),
        head_repository_name_with_owner: name_with_owner,
    })
}

/// A REST pull request in the shape of the GraphQL node.
fn rest_record(entry: &Value) -> Option<PullRecord> {
    let side = |name: &str| entry.get(name).cloned().unwrap_or_default();
    let (head, base) = (side("head"), side("base"));
    let head_repository = head.get("repo").filter(|repo| !repo.is_null());
    let repository_id = |side: &Value| side.pointer("/repo/id").and_then(Value::as_u64);
    let merged = trimmed(entry, "merged_at");
    record(&json!({
        "number": entry.get("number"),
        "title": entry.get("title"),
        "url": entry.get("html_url"),
        "baseRefName": base.get("ref"),
        "headRefName": head.get("ref"),
        "headRefOid": head.get("sha"),
        "state": if merged.is_some() { "MERGED" }
            else if text(entry, "state") == "closed" { "CLOSED" } else { "OPEN" },
        "isDraft": entry.get("draft"),
        "mergedAt": merged,
        "closedAt": entry.get("closed_at"),
        "updatedAt": entry.get("updated_at"),
        "isCrossRepository": head_repository.is_none() || repository_id(&head) != repository_id(&base),
        "headRepository": head_repository.map(|repo| json!({
            "name": repo.get("name"), "nameWithOwner": repo.get("full_name"),
        })),
        "headRepositoryOwner": head.pointer("/repo/owner/login")
            .map(|login| json!({ "login": login })),
    }))
}

fn unreadable(locator: &Locator) -> String {
    format!(
        "GitHub could not find the repository {} on {}, or the credential cannot see it.",
        locator.name_with_owner(),
        locator.host
    )
}

/// The branch a pull request is checked out on. A fork's default branch takes its owner's name,
/// so it does not collide with the checkout's own.
#[must_use]
pub fn checkout_branch_name(
    head_ref_name: &str,
    head_owner: Option<&str>,
    is_cross_repository: bool,
    default_branch: Option<&str>,
) -> String {
    match head_owner {
        Some(owner) if is_cross_repository && default_branch == Some(head_ref_name) => {
            format!("{owner}/{head_ref_name}")
        }
        _ => head_ref_name.to_owned(),
    }
}

fn git_said(stdout: Option<vanish_git::GitOutput>) -> String {
    stdout
        .filter(|out| out.exit_code == 0)
        .map(|out| out.stdout)
        .unwrap_or_default()
}

impl SourceControl {
    pub(super) async fn read_git(&self, cwd: &Path, args: &[&str]) -> String {
        let command = GitCommand::new("GitHubSourceControlProvider.gitRead", cwd)
            .args(args)
            .allow_failure();
        git_said(self.git.run(command, &CancellationToken::new()).await.ok())
    }

    /// The repository this checkout's pull requests belong to, as `gh` would pick it.
    pub async fn resolve_repository(&self, cwd: &Path, host_hint: Option<&str>) -> Result<Locator> {
        self.locate(cwd, host_hint)
            .await
            .map_err(Failed::during("resolveRepository"))
    }

    pub(super) async fn locate(
        &self,
        cwd: &Path,
        host_hint: Option<&str>,
    ) -> Result<Locator, Failed> {
        let env = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let default_host = host_hint
            .map(str::to_owned)
            .or_else(|| env("GH_HOST"))
            .unwrap_or_else(|| "github.com".to_owned())
            .to_ascii_lowercase();
        if let Some(found) =
            env("GH_REPO").and_then(|repo| remotes::parse_selector(&repo, &default_host))
        {
            return Ok(found);
        }
        let list = self.read_git(cwd, &["remote", "-v"]).await;
        let marks = self
            .read_git(
                cwd,
                &["config", "--get-regexp", r"^remote\..*\.gh-resolved$"],
            )
            .await;
        let (host, found) = remotes::resolve_repository(&list, &marks, host_hint, &default_host);
        found.ok_or_else(|| {
            Failed::new(format!(
                "No GitHub repository on {host} was found among this checkout's git remotes."
            ))
        })
    }

    pub(super) async fn rest(&self, rest: Rest, not_found: &str) -> Result<Value, Failed> {
        let operation = rest.operation;
        self.github
            .rest(rest)
            .await
            .and_then(|response| response.json(operation))
            .map_err(Failed::github(not_found))
    }

    fn asked(host: &str, operation: &'static str, path: String) -> Rest {
        let mut rest = Rest::get(host, operation, path);
        rest.allow_reserve = true;
        rest
    }

    /// Pull requests whose head is `selector` (a branch, or `owner:branch`), newest first.
    pub async fn list_by_head(
        &self,
        cwd: &Path,
        selector: &str,
        state: ListState,
        limit: usize,
        repository: Option<&str>,
    ) -> Result<Vec<PullRecord>> {
        self.by_head(cwd, selector, state, limit, repository)
            .await
            .map_err(Failed::during("listChangeRequests"))
    }

    pub(super) async fn by_head(
        &self,
        cwd: &Path,
        selector: &str,
        state: ListState,
        limit: usize,
        repository: Option<&str>,
    ) -> Result<Vec<PullRecord>, Failed> {
        let base = self.locate(cwd, None).await?;
        let locator = match repository {
            None => base,
            Some(name) => remotes::parse_selector(name, &base.host)
                .ok_or_else(|| Failed::new(format!("{name} is not a GitHub repository.")))?,
        };
        let limit = limit.clamp(1, 100);
        let selector = selector.trim();
        let owned = selector.split_once(':').filter(|(owner, branch)| {
            !owner.is_empty()
                && !branch.is_empty()
                && !owner.contains(|c: char| c == '/' || c.is_whitespace())
        });
        if let Some((owner, branch)) = owned {
            // Only REST filters a head by its owner.
            let states = match state {
                ListState::All => "all",
                ListState::Open => "open",
                _ => "closed",
            };
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("head", &format!("{owner}:{branch}"))
                .append_pair("state", states)
                .append_pair("sort", "created")
                .append_pair("direction", "desc")
                .append_pair("per_page", &OWNER_HEAD_SCAN_LIMIT.to_string())
                .finish();
            let mut rest = Rest::get(
                &locator.host,
                "listPullRequestsByHead",
                format!("{}/pulls?{query}", locator.rest_root()),
            );
            rest.allow_reserve = is_interactive();
            let rows = self.rest(rest, &unreadable(&locator)).await?;
            return Ok(rows
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(rest_record)
                .filter(|row| matches_state(state, row.state))
                .take(limit)
                .collect());
        }
        let states = match state {
            ListState::Open => json!(["OPEN"]),
            ListState::Closed => json!(["CLOSED"]),
            ListState::Merged => json!(["MERGED"]),
            ListState::All => json!(["OPEN", "CLOSED", "MERGED"]),
        };
        let input: Map<String, Value> = [
            ("owner", json!(locator.owner)),
            ("name", json!(locator.name)),
            ("head", json!(selector)),
            ("states", states),
            ("first", json!(limit)),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect::<HashMap<_, _>>()
        .into_iter()
        .collect();
        let (window, size) = if is_interactive() {
            HEAD_BATCH
        } else {
            BACKGROUND_HEAD_BATCH
        };
        let data = self
            .github
            .batched(
                &locator.host,
                "listPullRequestsByHead",
                "PullRequestsByHead",
                input,
                window,
                size,
            )
            .await
            .map_err(Failed::github(&unreadable(&locator)))?;
        let repository =
            object(&data, "repository").ok_or_else(|| Failed::not_found(unreadable(&locator)))?;
        Ok(nodes(repository, "pullRequests")
            .filter_map(record)
            .collect())
    }

    /// The pull request a number, URL or head branch names.
    pub async fn pull_request(&self, cwd: &Path, reference: &str) -> Result<PullRecord> {
        self.named(cwd, reference)
            .await
            .map_err(Failed::during("getChangeRequest"))
    }

    async fn named(&self, cwd: &Path, reference: &str) -> Result<PullRecord, Failed> {
        let (locator, number) = match remotes::parse_reference(reference) {
            Reference::Branch(branch) => {
                for state in [ListState::Open, ListState::All] {
                    let rows = self.by_head(cwd, &branch, state, 1, None).await?;
                    if let Some(found) = rows.into_iter().next() {
                        return Ok(found);
                    }
                }
                return Err(Failed::not_found("No pull request has this head branch."));
            }
            Reference::Number(number) => (self.locate(cwd, None).await?, number),
            Reference::Url(locator, number) => (locator, number),
        };
        let mut variables = Map::new();
        variables.insert("owner".to_owned(), json!(locator.owner));
        variables.insert("name".to_owned(), json!(locator.name));
        variables.insert("number".to_owned(), json!(number));
        let answer = self
            .github
            .graphql(
                &locator.host,
                "getPullRequest",
                crate::documents::document("PullRequestByNumber"),
                Value::Object(variables),
                true,
            )
            .await
            .map_err(Failed::github(PULL_REQUEST_NOT_FOUND))?;
        if !answer.errors.is_empty() {
            let error = crate::api::answer_error(&locator.host, "getPullRequest", answer);
            return Err(Failed::github(PULL_REQUEST_NOT_FOUND)(error));
        }
        let node = answer
            .data
            .pointer("/repository/pullRequest")
            .filter(|node| !node.is_null())
            .ok_or_else(|| Failed::not_found("The pull request does not exist."))?;
        record(node).ok_or_else(|| Failed::new("GitHub returned an invalid pull request."))
    }

    /// Opens a pull request. `head` is a branch, or `owner:branch` for a fork.
    pub async fn create_pull_request(
        &self,
        cwd: &Path,
        base: &str,
        head: &str,
        title: &str,
        body: &str,
        draft: bool,
    ) -> Result<Option<PullRecord>> {
        let create = async {
            let locator = self.locate(cwd, None).await?;
            let mut rest = Rest::send(
                &locator.host,
                "createPullRequest",
                Method::Post,
                format!("{}/pulls", locator.rest_root()),
            );
            rest.allow_reserve = true;
            let mut input = json!({
                "base": base, "head": head, "title": title, "body": body,
                "maintainer_can_modify": true,
            });
            if draft {
                input["draft"] = json!(true);
            }
            rest.body = Some(input);
            let created = self.rest(rest, &unreadable(&locator)).await?;
            Ok(rest_record(&created))
        };
        create.await.map_err(Failed::during("createChangeRequest"))
    }

    pub(super) async fn repository(
        &self,
        locator: &Locator,
        not_found: &str,
    ) -> Result<Value, Failed> {
        let rest = Self::asked(&locator.host, "getRepository", locator.rest_root());
        self.rest(rest, not_found).await
    }

    /// The default branch on GitHub.
    pub async fn default_branch(&self, cwd: &Path) -> Result<Option<String>> {
        let read = async {
            let locator = self.locate(cwd, None).await?;
            let repository = self.repository(&locator, PULL_REQUEST_NOT_FOUND).await?;
            Ok(trimmed(&repository, "default_branch"))
        };
        read.await.map_err(Failed::during("getDefaultBranch"))
    }

    /// Whether two names are one repository, a renamed one included.
    async fn same_repository(&self, host: &str, left: &str, right: &str) -> bool {
        let id = async |name: &str| {
            let locator = remotes::parse_selector(name, host)?;
            let key = format!("{host}/{}", name.to_lowercase());
            if let Some(id) = lock(&self.shared.ids).get(&key) {
                return Some(id);
            }
            let repository = self
                .repository(&locator, PULL_REQUEST_NOT_FOUND)
                .await
                .ok()?;
            let id = repository.get("id")?.as_u64()?;
            lock(&self.shared.ids).put(key, id);
            Some(id)
        };
        match (id(left).await, id(right).await) {
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
    }

    /// Whether [`Self::create_pull_request`] in `cwd` opens it in `repository`.
    pub(super) async fn creates_in(&self, cwd: &Path, repository: &str) -> bool {
        let Ok(target) = self.locate(cwd, None).await else {
            return false;
        };
        let selected = target.name_with_owner();
        selected.eq_ignore_ascii_case(repository)
            || self
                .same_repository(&target.host, &selected, repository)
                .await
    }

    fn clone_urls_of(repository: &Value) -> Result<CloneUrls, Failed> {
        let read = |key| {
            trimmed(repository, key)
                .ok_or_else(|| Failed::new("GitHub returned an invalid repository."))
        };
        Ok(CloneUrls {
            name_with_owner: read("full_name")?,
            url: read("html_url")?,
            ssh_url: read("ssh_url")?,
        })
    }

    async fn viewer_login(&self, host: &str) -> Result<String, Failed> {
        let user = self
            .rest(
                Self::asked(host, "getViewer", "user".to_owned()),
                PULL_REQUEST_NOT_FOUND,
            )
            .await?;
        trimmed(&user, "login").ok_or_else(|| Failed::new("GitHub request failed."))
    }

    /// Where to clone `repository` from. A bare name is one of the viewer's own.
    pub(super) async fn clone_urls(
        &self,
        cwd: Option<&Path>,
        repository: &str,
    ) -> Result<CloneUrls, Failed> {
        let host = match cwd {
            Some(cwd) => self.locate(cwd, None).await.ok().map(|found| found.host),
            None => None,
        }
        .or_else(|| std::env::var("GH_HOST").ok())
        .unwrap_or_else(|| "github.com".to_owned())
        .to_ascii_lowercase();
        let trimmed_name = repository.trim();
        let bare = trimmed_name.strip_suffix(".git").unwrap_or(trimmed_name);
        let locator = match remotes::parse_selector(repository, &host) {
            Some(locator) => locator,
            None if !bare.is_empty() && !bare.contains(|c: char| c == '/' || c.is_whitespace()) => {
                Locator {
                    owner: self.viewer_login(&host).await?,
                    name: bare.to_owned(),
                    host,
                }
            }
            None => return Err(Failed::new("Repositories are named owner/name.")),
        };
        let missing = format!(
            "Repository {} was not found. Check the owner and name and try again.",
            locator.name_with_owner()
        );
        let found = self
            .rest(
                Self::asked(&locator.host, "getRepository", locator.rest_root()),
                &missing,
            )
            .await
            .map_err(|failed| match failed.reason {
                Some("not-found") => Failed::not_found(missing.clone()),
                _ => failed,
            })?;
        Self::clone_urls_of(&found)
    }

    pub(super) async fn create_repository(
        &self,
        repository: &str,
        private: bool,
    ) -> Result<CloneUrls, Failed> {
        let default_host = std::env::var("GH_HOST")
            .ok()
            .map(|host| host.trim().to_ascii_lowercase())
            .filter(|host| !host.is_empty())
            .unwrap_or_else(|| "github.com".to_owned());
        let locator = remotes::parse_selector(repository, &default_host);
        let (host, owner, name) = match locator {
            Some(found) => (found.host, Some(found.owner), found.name),
            None => (default_host, None, repository.trim().to_owned()),
        };
        let mut path = "user/repos".to_owned();
        if let Some(owner) = &owner
            && !self.viewer_login(&host).await?.eq_ignore_ascii_case(owner)
        {
            path = format!("orgs/{}/repos", remotes::encode_segment(owner));
        }
        let mut rest = Rest::send(&host, "createRepository", Method::Post, path);
        rest.allow_reserve = true;
        rest.body = Some(json!({ "name": name, "private": private }));
        let missing = format!(
            "No organization named {} that this account can create repositories in.",
            owner.as_deref().unwrap_or("that")
        );
        let created = self.rest(rest, &missing).await?;
        Self::clone_urls_of(&created)
    }

    /// Checks the pull request out in `cwd`, adding the fork's remote when it comes from one, and
    /// returns it with the local branch it is on.
    pub async fn checkout(
        &self,
        cwd: &Path,
        reference: &str,
        force: bool,
        cancel: &CancellationToken,
    ) -> Result<(PullRecord, String)> {
        let during = Failed::during("checkoutChangeRequest");
        let pull = self.named(cwd, reference).await.map_err(&during)?;
        let base = match remotes::parse_reference(reference) {
            Reference::Url(locator, _) => locator,
            _ => self.locate(cwd, None).await.map_err(&during)?,
        };
        let base_name = base.name_with_owner().to_lowercase();
        let head_name = pull.head_repository_name_with_owner.clone();
        let cross = pull.is_cross_repository.unwrap_or_else(|| {
            head_name
                .as_ref()
                .is_some_and(|name| !name.eq_ignore_ascii_case(&base_name))
        });
        let list = self.read_git(cwd, &["remote", "-v"]).await;
        let remote_for = |wanted: &str| {
            remotes::parse_fetch_remotes(&list)
                .into_iter()
                .find(|(_, url)| {
                    let normalized = vanish_git::remote_url::normalize_git_remote_url(url);
                    let (host, path) = normalized.split_once('/').unwrap_or_default();
                    remotes::api_host_for_remote(url).as_deref().unwrap_or(host) == base.host
                        && path.eq_ignore_ascii_case(wanted)
                })
                .map(|(name, _)| name.to_owned())
        };
        let base_remote = async {
            match remote_for(&base_name) {
                Some(name) => Ok(name),
                None => self.driver.resolve_primary_remote_name(cwd, cancel).await,
            }
        };
        let default_branch = if cross {
            let repository = self
                .repository(&base, PULL_REQUEST_NOT_FOUND)
                .await
                .map_err(&during)?;
            trimmed(&repository, "default_branch")
        } else {
            None
        };
        let local = checkout_branch_name(
            &pull.head_ref_name,
            pull.head_repository_owner_login.as_deref(),
            cross,
            default_branch.as_deref(),
        );
        let git_failed = |_: DriverError| {
            during(Failed::new(
                "The pull request could not be checked out with git.",
            ))
        };
        let exists = self
            .driver
            .list_local_branch_names(cwd, cancel)
            .await
            .map_err(git_failed)?
            .contains(&local);

        // The head as a remote branch, or failing that the ref GitHub keeps for every pull request.
        let head_remote: Result<String, SourceError> = async {
            if !cross {
                return base_remote.await.map_err(git_failed);
            }
            let name = head_name
                .as_deref()
                .ok_or_else(|| during(Failed::new("The fork is gone.")))?;
            if let Some(known) = remote_for(name) {
                return Ok(known);
            }
            let locator = remotes::parse_selector(name, &base.host)
                .ok_or_else(|| during(Failed::new("The fork is gone.")))?;
            let fork = self
                .repository(&locator, PULL_REQUEST_NOT_FOUND)
                .await
                .map_err(&during)?;
            let origin = self
                .read_git(cwd, &["config", "--get-all", "remote.origin.url"])
                .await;
            let ssh = origin.lines().next().is_some_and(remotes::is_ssh_url);
            let url = text(&fork, if ssh { "ssh_url" } else { "html_url" });
            let preferred = pull
                .head_repository_owner_login
                .as_deref()
                .unwrap_or("fork");
            self.driver
                .ensure_remote(cwd, preferred, url, cancel)
                .await
                .map_err(git_failed)
        }
        .await;
        let tracked = match head_remote {
            Ok(remote) => self
                .driver
                .fetch_remote_tracking_branch(cwd, &remote, &pull.head_ref_name, cancel)
                .await
                .is_ok()
                .then_some(remote),
            Err(_) => None,
        };
        let target = match &tracked {
            Some(remote) => format!("refs/remotes/{remote}/{}", pull.head_ref_name),
            None => {
                let remote = match remote_for(&base_name) {
                    Some(name) => name,
                    None => self
                        .driver
                        .resolve_primary_remote_name(cwd, cancel)
                        .await
                        .map_err(git_failed)?,
                };
                self.driver
                    .fetch_ref_commit(
                        cwd,
                        Some(&remote),
                        &format!("refs/pull/{}/head", pull.number),
                        cancel,
                    )
                    .await
                    .map_err(git_failed)?
            }
        };
        if !exists {
            self.driver
                .create_branch(cwd, &local, &target, cancel)
                .await
                .map_err(git_failed)?;
        }
        let switch = SwitchRefInput {
            cwd: cwd.to_path_buf(),
            ref_name: local.clone(),
        };
        self.driver
            .switch_ref(&switch, cancel)
            .await
            .map_err(git_failed)?;
        if exists {
            let how: &[&str] = if force {
                &["reset", "--hard", "--quiet"]
            } else {
                &["merge", "--ff-only", "--quiet"]
            };
            let command =
                GitCommand::new("GitHubSourceControlProvider.checkoutPullRequest.sync", cwd)
                    .args(how)
                    .arg(&target);
            self.git.run(command, cancel).await.map_err(|_| {
                during(Failed::new(
                    "The pull request could not be checked out with git.",
                ))
            })?;
            self.driver.invalidate_refs(cwd).await;
        }
        if let Some(remote) = &tracked {
            self.driver
                .set_branch_upstream(cwd, &local, remote, &pull.head_ref_name, cancel)
                .await
                .map_err(git_failed)?;
        }
        Ok((pull, local))
    }
}

fn matches_state(wanted: ListState, state: State) -> bool {
    match wanted {
        ListState::All => true,
        ListState::Open => state == State::Open,
        ListState::Closed => state == State::Closed,
        ListState::Merged => state == State::Merged,
    }
}
