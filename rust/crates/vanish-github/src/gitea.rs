//! The user's Gitea CLI. An instance must come from an active account, even
//! for a public repository. Keep CLI diagnostics and authentication data out
//! of the log, the wire, and errors saved on a thread.

mod pulls;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::{Mutex, Semaphore, watch};
use vanish_contracts::pull::{instance, repository_url};
use vanish_git::homes;

use crate::gh::{self, GhProgram};
use crate::repo::{self, Locator};
use crate::value::{flag, text, trimmed};
use crate::{Error, Result};

const LOCAL: Duration = Duration::from_secs(5);
const REQUEST: Duration = Duration::from_secs(30);
const HOLD: Duration = Duration::from_secs(30);
const STATUS: &str = "host,user,active,credential_available,verified,error";

#[derive(Clone, Debug)]
pub struct GiteaAccount {
    pub host: String,
    /// Absent if the active account lacks a credential.
    pub user: Option<String>,
    /// A failed verification can be a network outage.
    uncertain: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GiteaDiscovery {
    pub version: Option<String>,
    pub accounts: Vec<GiteaAccount>,
    pub failed: bool,
}

#[derive(Debug)]
struct Found {
    at: Instant,
    discovery: GiteaDiscovery,
    ssh_read: bool,
}

/// Already discovered instance roots. A shell snapshot may use these for
/// display, but only a fresh CLI account check can authorize a request.
#[derive(Clone, Debug, Default)]
pub struct GiteaHosts {
    roots: BTreeSet<String>,
    ssh: BTreeMap<String, Option<String>>,
}

impl GiteaHosts {
    /// The web page of this remote, if an unambiguous mapping is already known.
    #[must_use]
    pub fn web_url(&self, remote: &str) -> Option<String> {
        if self.roots.is_empty() {
            return None;
        }
        let remote = homes::display_url(remote)?;
        let (root, slug) = if let Some((root, slug)) = repository_url(&remote) {
            (self.roots.get(&root)?, slug)
        } else {
            let (address, slug) = ssh_remote(&remote)?;
            (self.ssh.get(&address)?.as_ref()?, slug)
        };
        valid_repo(&slug).then(|| format!("{root}/{slug}"))
    }
}

fn ssh_remote(remote: &str) -> Option<(String, String)> {
    let url = url::Url::parse(remote).ok()?;
    if url.scheme() != "ssh" {
        return None;
    }
    let path = url.path().strip_prefix('/')?.trim_end_matches('/');
    let slug = path.strip_suffix(".git").unwrap_or(path);
    if !valid_repo(slug) {
        return None;
    }
    Some((homes::host(remote)?, slug.to_owned()))
}

#[derive(Debug)]
struct Shared {
    program: GhProgram,
    found: Mutex<Option<Found>>,
    hosts: watch::Sender<GiteaHosts>,
    slots: Semaphore,
}

/// No background task. Only demand starts a CLI or renews the short cache.
#[derive(Clone, Debug, Default)]
pub struct Gitea(Option<Arc<Shared>>);

fn unreadable() -> Error {
    Error::failed("The Gitea CLI returned an unreadable answer. Check the installed version of gt.")
}

fn run_error(error: gh::RunError, failed: impl FnOnce() -> Error) -> Error {
    match error {
        gh::RunError::Missing => Error::GiteaCliMissing,
        _ => failed(),
    }
}

fn parse_json(stdout: &[u8]) -> Result<Value> {
    let source = std::str::from_utf8(stdout).map_err(|_| unreadable())?;
    vanish_contracts::json::from_str(source).map_err(|_| unreadable())
}

fn accounts(rows: &Value) -> Result<Vec<GiteaAccount>> {
    let mut found = BTreeMap::new();
    for row in rows.as_array().ok_or_else(unreadable)? {
        let host = instance(text(row, "host")).ok_or_else(unreadable)?;
        let (user, uncertain) = found.entry(host).or_insert((None, false));
        if !row["active"].as_bool().ok_or_else(unreadable)? {
            continue;
        }
        let credential = row["credential_available"]
            .as_bool()
            .ok_or_else(unreadable)?;
        if trimmed(row, "error").is_some()
            || (!row["verified"].is_null() && row["verified"].as_bool() != Some(true))
        {
            *uncertain = true;
        } else if credential {
            *user = trimmed(row, "user").filter(|login| valid_part(login));
            *uncertain = user.is_none();
        }
    }
    Ok(found
        .into_iter()
        .map(|(host, (user, uncertain))| GiteaAccount {
            host,
            user,
            uncertain,
        })
        .collect())
}

fn valid_part(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && !part.starts_with('-')
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~'))
}

fn valid_repo(name: &str) -> bool {
    name.split_once('/')
        .is_some_and(|(owner, name)| valid_part(owner) && valid_part(name))
}

fn locator(host: String, slug: &str) -> Option<Locator> {
    if !valid_repo(slug) {
        return None;
    }
    let (owner, name) = slug.split_once('/')?;
    Some(Locator {
        host,
        owner: owner.to_owned(),
        name: name.to_owned(),
    })
}

impl Shared {
    async fn local(&self, args: &[&str]) -> Result<Vec<u8>> {
        let args = args.iter().map(|s| (*s).to_owned()).collect();
        let out = gh::run_gt(&self.program, args, LOCAL, 256 * 1024)
            .await
            .map_err(|error| run_error(error, unreadable))?;
        if out.code != Some(0) || out.truncated {
            return Err(unreadable());
        }
        Ok(out.stdout)
    }

    async fn discover(&self, version: Option<String>) -> GiteaDiscovery {
        let version = match version {
            Some(version) => version,
            None => {
                let bytes = match self.local(&["--version"]).await {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        return GiteaDiscovery {
                            failed: !matches!(error, Error::GiteaCliMissing),
                            ..Default::default()
                        };
                    }
                };
                let Some(version) = std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|line| line.strip_prefix("gt version "))
                    .and_then(|tail| tail.split_whitespace().next())
                    .filter(|value| value.len() <= 64 && valid_part(value))
                else {
                    return GiteaDiscovery {
                        failed: true,
                        ..Default::default()
                    };
                };
                format!("gt version {version}")
            }
        };
        let rows = self
            .local(&["auth", "status", "--json", STATUS])
            .await
            .and_then(|bytes| parse_json(&bytes))
            .and_then(|value| accounts(&value));
        if matches!(rows, Err(Error::GiteaCliMissing)) {
            return GiteaDiscovery::default();
        }
        GiteaDiscovery {
            version: Some(version),
            failed: rows.is_err(),
            accounts: rows.unwrap_or_default(),
        }
    }

    async fn found<'a>(&self, held: &'a mut Option<Found>, fresh: bool) -> &'a mut Found {
        match held {
            Some(found) if !fresh && found.at.elapsed() < HOLD => found,
            slot => {
                let version = slot
                    .as_ref()
                    .filter(|_| !fresh)
                    .and_then(|f| f.discovery.version.clone());
                let discovery = self.discover(version).await;
                let roots = discovery
                    .accounts
                    .iter()
                    .filter(|a| a.user.is_some())
                    .map(|a| a.host.clone())
                    .collect();
                self.hosts.send_if_modified(|known| {
                    if known.roots == roots {
                        return false;
                    }
                    known.roots = roots;
                    // Adding an instance may make a previous alias ambiguous.
                    known.ssh.clear();
                    true
                });
                slot.insert(Found {
                    at: Instant::now(),
                    discovery,
                    ssh_read: false,
                })
            }
        }
    }

    async fn ssh_hosts(
        &self,
        discovery: &GiteaDiscovery,
    ) -> Result<BTreeMap<String, Option<String>>> {
        let mut map = BTreeMap::new();
        for account in &discovery.accounts {
            if account.user.is_none() {
                continue;
            }
            let bytes = self
                .local(&[
                    "config",
                    "get",
                    "ssh_host",
                    "--host",
                    &account.host,
                    "--json",
                    "ssh_host",
                ])
                .await?;
            let config = parse_json(&bytes)?;
            let address = match config["ssh_host"].as_str().ok_or_else(unreadable)? {
                "" => url::Url::parse(&account.host)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_owned)),
                ssh => homes::host(&format!("ssh://{ssh}/")),
            }
            .ok_or_else(unreadable)?;
            // An SSH address carries no base path. Ambiguity is a refusal.
            map.entry(address)
                .and_modify(|previous| *previous = None)
                .or_insert_with(|| Some(account.host.clone()));
        }
        Ok(map)
    }
}

impl Gitea {
    pub(crate) fn enabled(&self) -> bool {
        self.0.is_some()
    }

    #[must_use]
    pub fn new(program: GhProgram) -> Self {
        Self(Some(Arc::new(Shared {
            program,
            found: Mutex::default(),
            hosts: watch::channel(GiteaHosts::default()).0,
            slots: Semaphore::new(3),
        })))
    }

    /// Follow the addresses learned by on-demand reads. This starts no CLI.
    #[must_use]
    pub fn known_hosts(&self) -> watch::Receiver<GiteaHosts> {
        self.0.as_ref().map_or_else(
            || watch::channel(GiteaHosts::default()).1,
            |shared| shared.hosts.subscribe(),
        )
    }

    pub async fn discover(&self) -> GiteaDiscovery {
        let Some(shared) = &self.0 else {
            return GiteaDiscovery::default();
        };
        let mut held = shared.found.lock().await;
        shared.found(&mut held, true).await.discovery.clone()
    }

    pub(crate) async fn account(&self, host: &str) -> Result<String> {
        let shared = self.0.as_ref().ok_or(Error::GiteaCliMissing)?;
        let mut held = shared.found.lock().await;
        let discovery = &shared.found(&mut held, false).await.discovery;
        if discovery.failed {
            return Err(unreadable());
        }
        if discovery.version.is_none() {
            return Err(Error::GiteaCliMissing);
        }
        let account = discovery
            .accounts
            .iter()
            .find(|account| account.host == host)
            .ok_or(Error::GiteaNotSignedIn)?;
        if account.uncertain {
            return Err(unreadable());
        }
        account.user.clone().ok_or(Error::GiteaNotSignedIn)
    }

    pub async fn signed_in(&self, host: &str) -> bool {
        self.account(host).await.is_ok()
    }

    /// An explicit move may need to match an SSH primary to an HTTPS checkout.
    /// Only read local CLI settings. A public GitHub address never needs gt.
    pub async fn ssh_page(&self, remote: &str, confirm: bool) -> Option<String> {
        let address = homes::display_url(remote)?;
        if !address.starts_with("ssh://")
            || homes::host(&address)?.eq_ignore_ascii_case("github.com")
        {
            return None;
        }
        let found = self.locate_ssh(&address, confirm).await?;
        Some(format!("{}/{}", found.host, found.name_with_owner()))
    }

    /// The spelling of an SSH remote can differ entirely from its web address.
    /// Read only the CLI's public SSH setting for already known instances.
    pub(crate) async fn locate(&self, remote: &str) -> Option<Locator> {
        self.locate_remote(remote, false).await
    }

    pub(crate) async fn locate_remote(&self, remote: &str, fresh: bool) -> Option<Locator> {
        let remote = homes::display_url(remote)?;
        if let Some((host, slug)) = repository_url(&remote) {
            if fresh {
                self.discover().await;
            }
            self.account(&host).await.ok()?;
            return locator(host, &slug);
        }
        self.locate_ssh(&remote, fresh).await
    }

    async fn locate_ssh(&self, remote: &str, fresh: bool) -> Option<Locator> {
        let (address, slug) = ssh_remote(remote)?;
        let shared = self.0.as_ref()?;
        let mut held = shared.found.lock().await;
        let found = shared.found(&mut held, fresh).await;
        if !found.ssh_read {
            let aliases = shared.ssh_hosts(&found.discovery).await;
            found.ssh_read = aliases.is_ok();
            let ssh = aliases.unwrap_or_default();
            shared.hosts.send_if_modified(|known| {
                if known.ssh == ssh {
                    return false;
                }
                known.ssh = ssh;
                true
            });
        }
        let host = shared.hosts.borrow().ssh.get(&address)?.clone()?;
        locator(host, &slug)
    }

    async fn read(&self, host: &str, slug: &str, args: &[&str]) -> Result<Value> {
        if !valid_repo(slug) {
            return Err(unreadable());
        }
        let user = self.account(host).await?;
        let shared = self.0.as_ref().ok_or(Error::GiteaCliMissing)?;
        let _slot = shared.slots.acquire().await.map_err(|_| unreadable())?;
        let flags = ["--host", host, "--user", &user, "--repo", slug];
        let cli = args
            .iter()
            .chain(&flags)
            .map(|arg| (*arg).to_owned())
            .collect();
        let failed = || {
            Error::failed(
                "Gitea did not answer this request. Check the repository and gt auth status.",
            )
        };
        let out = gh::run_gt(&shared.program, cli, REQUEST, 8 * 1024 * 1024)
            .await
            .map_err(|error| run_error(error, failed))?;
        if out.truncated {
            return Err(unreadable());
        }
        // gt prints the checks as JSON even when one has failed or is still pending.
        if args.starts_with(&["pr", "checks"]) && matches!(out.code, Some(1 | 8)) {
            let value = parse_json(&out.stdout)?;
            if value.as_array().is_some_and(|items| !items.is_empty()) {
                return Ok(value);
            }
        }
        if out.code != Some(0) {
            return Err(failed());
        }
        parse_json(&out.stdout)
    }

    pub(crate) async fn repository(&self, host: &str, slug: &str) -> Result<Value> {
        let mut found = self
            .read(
                host,
                slug,
                &[
                    "repo",
                    "view",
                    "--json",
                    "full_name,url,ssh_url,clone_url,default_branch",
                ],
            )
            .await?;
        if !text(&found, "full_name").eq_ignore_ascii_case(slug)
            || !repository_url(text(&found, "url"))
                .is_some_and(|(root, path)| root == host && path.eq_ignore_ascii_case(slug))
        {
            return Err(unreadable());
        }
        found["html_url"] = found["url"].clone();
        Ok(found)
    }

    /// Ask for admin-only information only when comparing two chosen homes.
    /// A remote error can include the mirror URL with its credentials. Report
    /// the cause when known and never forward the raw diagnostic.
    pub(crate) async fn mirror_error(&self, locator: &Locator, target: &str) -> Option<String> {
        let slug = locator.name_with_owner();
        let path = format!("repos/{}", repo::encode_path(&slug));
        let info = self
            .read(&locator.host, &slug, &["api", &path])
            .await
            .ok()?;
        if !flag(&info["permissions"], "admin") {
            return None;
        }
        let mirrors = self
            .read(
                &locator.host,
                &slug,
                &["api", &format!("{path}/push_mirrors")],
            )
            .await
            .ok()?;
        let target = homes::display_url(target)?;
        let target = target.trim_end_matches('/').trim_end_matches(".git");
        let entry = mirrors.as_array()?.iter().find(|row| {
            homes::display_url(text(row, "remote_address")).is_some_and(|url| {
                url.trim_end_matches('/')
                    .trim_end_matches(".git")
                    .eq_ignore_ascii_case(target)
            })
        })?;
        let error = trimmed(entry, "last_error")?.to_ascii_lowercase();
        let message = if error.contains("authentication")
            || error.contains("permission denied")
            || error.contains("403")
        {
            "The mirror refused Gitea's sign-in."
        } else if error.contains("non-fast-forward") {
            "The mirror rejected an update because its branch had changed."
        } else if error.contains("timeout") || error.contains("timed out") {
            "Gitea timed out while updating the mirror."
        } else if error.contains("not found") {
            "Gitea could not find the mirror repository."
        } else {
            "Gitea reported a push mirror error. See the repository's mirror settings for details."
        };
        Some(message.to_owned())
    }
}
