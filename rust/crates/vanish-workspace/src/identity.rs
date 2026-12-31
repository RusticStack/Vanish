//! Which repository a folder belongs to, told by its remotes. GitHub is the only host recognized by
//! name.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};
use vanish_contracts::RepositoryIdentity;
use vanish_git::homes::{self, is_github_host};
use vanish_git::remote_url::normalize_git_remote_url;

use crate::blocking;
use crate::collate::locale_compare;
use crate::git::{self, Git};

const CAPACITY: usize = 512;
/// Minute by minute sweeps need cached answers; cloning and publishing ask afresh.
const FOUND_TTL: Duration = Duration::from_secs(15 * 60);
const MISSING_TTL: Duration = Duration::from_secs(60);
/// Every project may be asked about at once.
pub const GIT_PROCESSES: usize = 4;
const TIMEOUT: Duration = Duration::from_secs(10);
const SSH_TIMEOUT: Duration = Duration::from_secs(5);
const OUTPUT_MAX: usize = 1024 * 1024;

/// Git did not answer (a stalled disk), so the repository is unknown, not missing.
#[derive(Debug, thiserror::Error)]
#[error("Git did not answer while reading the repository identity.")]
pub struct Unavailable;

/// The configuration `ssh -G` would use for a destination; it opens no connection.
pub type SshConfig = dyn Fn(&str) -> Option<String> + Send + Sync;

struct Cached {
    identity: Option<RepositoryIdentity>,
    until: Instant,
    config: Option<ConfigStamp>,
    picker: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ConfigStamp {
    changed: std::time::SystemTime,
    length: u64,
}

/// Linked worktrees, bare repositories and subfolders do not have this file. For
/// them use the full lookup. An explicit selection always asks Git again.
fn config_stamp(cwd: &str) -> Option<ConfigStamp> {
    let path = Path::new(cwd).join(".git/config");
    blocking::run(cwd, move || {
        let metadata = std::fs::metadata(path).ok()?;
        Some(ConfigStamp {
            changed: metadata.modified().ok()?,
            length: metadata.len(),
        })
    })
    .ok()
    .flatten()
}

#[derive(Default)]
struct Project {
    current: Option<Arc<Cached>>,
    // The last published answer survives a refresh, even if Git fails.
    shown: Option<Arc<Cached>>,
}

#[derive(Default)]
struct Cache {
    projects: HashMap<String, Project>,
    recent: HashMap<String, Arc<Cached>>,
    invalidations: u64,
}

impl Cache {
    fn get(&self, cwd: &str) -> Option<&Arc<Cached>> {
        match self.projects.get(cwd) {
            Some(project) => project.current.as_ref(),
            None => self.recent.get(cwd),
        }
    }

    fn insert(&mut self, cwd: &str, answer: Cached) {
        if let Some(project) = self.projects.get_mut(cwd) {
            project.current = Some(Arc::new(answer));
            return;
        }
        if self.recent.len() >= CAPACITY
            && !self.recent.contains_key(cwd)
            && let Some(evict) = self
                .recent
                .iter()
                .min_by_key(|(_, entry)| entry.until)
                .map(|(root, _)| root.clone())
        {
            self.recent.remove(&evict);
        }
        self.recent.insert(cwd.to_owned(), Arc::new(answer));
    }
}

pub struct RepositoryIdentities {
    git: Arc<dyn Git>,
    ssh: Box<SshConfig>,
    cache: Mutex<Cache>,
    running: Mutex<usize>,
    freed: Condvar,
}

fn pattern(text: &str) -> Option<Regex> {
    Regex::new(text).ok()
}

macro_rules! patterns {
    ($($name:ident: $pattern:literal;)*) => {
        $(static $name: LazyLock<Option<Regex>> = LazyLock::new(|| pattern($pattern));)*
    };
}

patterns! {
    SCHEME: r"(?i)^[a-z][a-z0-9+.-]*://";
    DRIVE: r"(?i)^[a-z]:[\\/]";
    SCP_WITH_USER: r"^[^-@/\\:\s][^/\\:\s]*@[^@:/]+:";
    SCP_WITHOUT_USER: r"^([^@:/\\\s-][^@:/\\\s]+):/?(?:[^/\s]| )+(?:/+(?:[^/\s]| )+)*/*$";
    FETCH_LINE: r"^([^\t]+)\t(.+) \((fetch|push)\)(?:\s+\[[^\]]+\])?$";
    CONFIGURED_URL: r"^remote\.([^ ]+)\.url(?: (.*))?$";
    MARK: r"^remote\.(.+)\.gh-resolved\s+(\S+)$";
    EMPTY_URL: r"^remote\.[^ ]+\.url ?$";
    VERSION: r"(\d+)\.(\d+)";
    HELPER: r"(?i)^([a-z][a-z0-9+.-]*::)((?s).*)$";
    AUTHORITY: r"(?i)^([a-z][a-z0-9+.-]*://)([^/]*)((?s).*)$";
    PATH_IN_URL: r"(?i)^(?:[^@/:\s]+@[^:/\s]+:/?|[^@:/\\\s]{2,}:/?|(?:ssh|https?|git)://[^/\s]+/)((?:[^/\s]+(?: +[^/\s]+)*/)+[^/\s]+?(?: +[^/\s]+?)*)(?:\.git)?/?$";
    SSH_REMOTE: r"(?s)^((?:ssh://)?)((?:[^-@/:][^@/:]*@)?)([A-Za-z0-9][A-Za-z0-9._-]*)([:/].*)$";
    SSH_HOST: r"^[a-z0-9][a-z0-9.-]*$";
    IPV4: r"^[\d.]+$";
}

fn captures<'t>(pattern: &LazyLock<Option<Regex>>, text: &'t str) -> Option<regex::Captures<'t>> {
    pattern.as_ref()?.captures(text)
}

fn matches(pattern: &LazyLock<Option<Regex>>, text: &str) -> bool {
    pattern.as_ref().is_some_and(|regex| regex.is_match(text))
}

fn scp_host_without_user(url: &str) -> Option<&str> {
    let found = captures(&SCP_WITHOUT_USER, url)?;
    // `::` names a remote helper, not a host.
    let host = found.get(1)?;
    (!url[host.end() + 1..].starts_with(':')).then(|| host.as_str())
}

/// The host a remote names, with its port where the URL has one, and without it.
fn remote_host(remote: &str) -> Option<(String, String)> {
    let remote = remote.trim();
    let with_user = || {
        let colon = remote.find(':')?;
        if remote.contains("://") || remote.find('/').is_some_and(|slash| slash < colon) {
            return None;
        }
        let user_host = &remote[..colon];
        if user_host.starts_with('-') || remote[colon + 1..].starts_with('-') {
            return None;
        }
        let host = &user_host[user_host.rfind('@').filter(|&at| at > 0)? + 1..];
        (!host.trim().is_empty() && !host.contains('[')).then_some(host)
    };
    let host = match with_user().or_else(|| scp_host_without_user(remote)) {
        Some(host) => host.to_lowercase(),
        None => {
            let url = url::Url::parse(remote).ok()?;
            let host = url.host_str()?;
            match url.port().filter(|_| url.scheme() != "ssh") {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            }
            .to_lowercase()
        }
    };
    let name = host
        .rsplit_once(':')
        .filter(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
        .map_or_else(|| host.clone(), |(name, _)| name.to_owned());
    Some((host, name))
}

fn is_recognized(remote: &str) -> bool {
    remote_host(remote).is_some_and(|(_, name)| is_github_host(&name))
}

/// Local paths such as GitButler's `gb-local=.` would give unrelated repositories one
/// identity.
fn is_local(url: &str) -> bool {
    if url
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        return true;
    }
    if matches(&SCHEME, url) {
        return false;
    }
    if matches(&DRIVE, url) {
        return true;
    }
    // Git reads `host:path` only when the colon comes before any slash.
    let slash = url.find(['/', '\\']);
    url.find(':')
        .is_none_or(|colon| slash.is_some_and(|slash| slash < colon))
}

/// `github:owner/repo` reads as scp syntax with a dotless host.
fn is_shorthand(url: &str) -> bool {
    !matches(&SCHEME, url) && remote_host(url).is_some_and(|(_, name)| !name.contains('.'))
}

fn without_credentials(url: &str) -> String {
    let url = url.trim_start();
    if let Some(helper) = captures(&HELPER, url) {
        return format!("{}{}", &helper[1], without_credentials(&helper[2]));
    }
    let clean = url.split(['?', '#']).next().unwrap_or_default();
    let Some(parts) = captures(&AUTHORITY, clean) else {
        return clean.to_owned();
    };
    let (scheme, authority, path) = (&parts[1], &parts[2], &parts[3]);
    // A login may hold `@`: the last one separates the host.
    let (login, host) = authority
        .rsplit_once('@')
        .map_or((None, authority), |(login, host)| (Some(login), host));
    let address = format!("{host}{path}");
    // Git reaches these over SSH, where the user is part of the address.
    if !matches!(scheme, "ssh://" | "git+ssh://" | "ssh+git://") {
        return format!("{scheme}{address}");
    }
    let user = login
        .and_then(|login| login.split(':').next())
        .unwrap_or_default();
    let at = if user.is_empty() { "" } else { "@" };
    format!("{scheme}{user}{at}{address}")
}

/// `git remote -v` applies `url.*.insteadOf`, which can point at a mirror: a recognized
/// configured URL wins unless it is a shorthand rewritten to a host.
fn fetch_urls(listed: &str, configured: &HashMap<&str, &str>) -> HashMap<String, String> {
    let mut remotes = HashMap::new();
    for line in listed.lines() {
        let Some(found) = captures(&FETCH_LINE, line.trim_end_matches('\r')) else {
            continue;
        };
        let (name, fetch) = (&found[1], &found[2]);
        let url = match configured.get(name) {
            Some(&set) if is_recognized(set) && !(is_shorthand(set) && is_recognized(fetch)) => set,
            _ => fetch,
        };
        if &found[3] == "fetch" && !is_local(url) {
            // The identity names the remote, not the login used to reach it.
            remotes.insert(name.to_owned(), without_credentials(url));
        }
    }
    remotes
}

/// `gh repo set-default` marks one remote; the identity follows the mark, since pull
/// requests are read from there.
fn marked_remote<'a>(
    remotes: &'a HashMap<String, String>,
    config: &str,
) -> Option<(&'a String, &'a String)> {
    let mut marks = config.lines().filter_map(|line| {
        let found = captures(&MARK, line.trim())?;
        let remote = remotes.get_key_value(&found[1])?;
        Some((remote, found[2].to_owned()))
    });
    let ((name, url), value) = marks.next()?;
    // Several marks are ambiguous.
    if marks.next().is_some() {
        return None;
    }
    if value == "base" {
        return Some((name, url));
    }
    let host = remote_host(url)?.0;
    let marked = value.to_lowercase();
    remotes.iter().find(|(_, url)| {
        remote_host(url).is_some_and(|(other, _)| other == host)
            && normalize_git_remote_url(url)
                .split_once('/')
                .is_some_and(|(_, path)| path == marked)
    })
}

fn primary_remote<'a>(
    remotes: &'a HashMap<String, String>,
    config: &str,
    selected: Option<&str>,
) -> Option<(&'a String, &'a String)> {
    if let Some(selected) = selected {
        return remotes.get_key_value(selected);
    }
    let preferred = marked_remote(remotes, config)
        .or_else(|| remotes.get_key_value("upstream"))
        .or_else(|| remotes.get_key_value("origin"))
        .or_else(|| remotes.iter().min_by(|a, b| locale_compare(a.0, b.0)))?;
    // A GitHub mirror may be marked by gh, which doesn't know the original forge.
    if let Some(origin) = remotes.get_key_value("origin")
        && !is_recognized(origin.1)
        && is_recognized(preferred.1)
    {
        return Some(origin);
    }
    Some(preferred)
}

/// Key a verified web address in exactly the same way as a clone of that address.
#[must_use]
pub fn web_key(address: &str) -> String {
    repository_key(address, &normalize_git_remote_url(address))
}

/// Separate instances can share a host and an owner/repository. Only the latter
/// pair is case-insensitive on a forge served under a path prefix.
fn repository_key(url: &str, normalized: &str) -> String {
    let Some((_, path)) = normalized
        .split_once('/')
        .filter(|(_, path)| !path.starts_with('/'))
    else {
        return normalized.to_owned();
    };
    let Some(host) = homes::host(url) else {
        return normalized.to_owned();
    };
    if let Some((prefix, repo)) = path.rsplit_once('/')
        && let Some((_, owner)) = prefix.rsplit_once('/')
        && let Some(address) = homes::display_url(url)
        && let Ok(url) = url::Url::parse(&address)
        && let Some(base) = url.path().trim_matches('/').rsplitn(3, '/').nth(2)
    {
        return format!("{host}/{base}/{owner}/{repo}");
    }
    format!("{host}/{path}")
}

/// The path as the remote spells it, when it names the same repository as the key.
fn repository_path(key: &str, remote: &str) -> String {
    let canonical = key.split_once('/').map_or("", |(_, path)| path);
    let remote = remote.trim();
    let remote = if matches(&SCHEME, remote) {
        remote.split(['?', '#']).next().unwrap_or_default()
    } else {
        remote
    };
    let helper = remote
        .split_once(':')
        .is_some_and(|(_, rest)| rest.starts_with(':'));
    let written = (!helper)
        .then(|| captures(&PATH_IN_URL, remote))
        .flatten()
        .map(|found| found[1].trim().to_owned());
    written
        .filter(|path| {
            normalize_git_remote_url(&format!("https://host/{path}")) == format!("host/{canonical}")
        })
        .unwrap_or_else(|| canonical.to_owned())
}

fn identity_of(
    remotes: &HashMap<String, String>,
    name: &str,
    url: &str,
    key_url: &str,
    origin_key_url: Option<&str>,
    root: &str,
) -> Option<RepositoryIdentity> {
    let normalized = normalize_git_remote_url(key_url);
    let key = repository_key(key_url, &normalized);
    let path = repository_path(&normalized, url);
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let mut identity = json!({
        "canonicalKey": key,
        "locator": { "source": "git-remote", "remoteName": name, "remoteUrl": url },
        "rootPath": root,
    });
    let mut set = |field: &str, value: Option<Value>| {
        if let Some(value) = value {
            identity[field] = value;
        }
    };
    set("displayName", (!path.is_empty()).then(|| json!(path)));
    set("provider", is_recognized(url).then(|| json!("github")));
    set(
        "owner",
        segments.iter().rev().nth(1).map(|owner| json!(owner)),
    );
    set("name", segments.last().map(|name| json!(name)));
    if let Some(origin) = remotes.get("origin") {
        let address = origin_key_url.unwrap_or(origin);
        let normalized = normalize_git_remote_url(address);
        let origin_key = repository_key(address, &normalized);
        if origin_key != key {
            let mut found = json!({ "canonicalKey": origin_key, "remoteUrl": origin });
            let display = repository_path(&normalized, origin);
            if !display.is_empty() {
                found["displayName"] = json!(display);
            }
            set("origin", Some(found));
        }
    }
    serde_json::from_value(identity)
        .inspect_err(|error| tracing::warn!(%error, root, "unusable repository identity"))
        .ok()
}

fn run_ssh(destination: &str) -> Option<String> {
    let mut child = Command::new("ssh")
        .args(["-G", destination])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = child.stdout.take()?;
    let reader = std::thread::Builder::new()
        .spawn(move || {
            let mut text = String::new();
            io::Read::read_to_string(&mut io::Read::take(out, 64_000), &mut text).map(|_| text)
        })
        .ok()?;
    let deadline = Instant::now() + SSH_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return status.success().then(|| reader.join().ok()?.ok()).flatten();
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

impl RepositoryIdentities {
    #[must_use]
    pub fn new(git: Arc<dyn Git>) -> Self {
        Self::with_ssh_config(git, Box::new(run_ssh))
    }

    #[must_use]
    pub fn with_ssh_config(git: Arc<dyn Git>, ssh: Box<SshConfig>) -> Self {
        Self {
            git,
            ssh,
            cache: Mutex::default(),
            running: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    fn git(&self, cwd: &str, args: &[&str]) -> Result<(i32, String), Unavailable> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        while *running >= GIT_PROCESSES {
            running = self
                .freed
                .wait(running)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *running += 1;
        drop(running);
        let output = git::collect(&*self.git, cwd, args, b"", TIMEOUT, OUTPUT_MAX);
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.freed.notify_one();
        let output = output.filter(|out| !out.truncated).ok_or(Unavailable)?;
        Ok((
            output.code,
            String::from_utf8_lossy(&output.stdout).into_owned(),
        ))
    }

    /// The folder whose remotes speak for `cwd`: the top of a checkout, or a bare
    /// repository itself.
    fn root(&self, cwd: &str) -> Result<Option<(String, bool)>, Unavailable> {
        let folder = cwd.to_owned();
        let is_folder = blocking::run(cwd, move || match std::fs::metadata(&folder) {
            Ok(info) => info.is_dir(),
            Err(error) => error.kind() != io::ErrorKind::NotFound,
        })
        .map_err(|_| Unavailable)?;
        if !is_folder {
            return Ok(None);
        }
        let (code, out) = self.git(cwd, &["rev-parse", "--show-toplevel"])?;
        if code == 0 {
            // Git appends LF; a CR before it belongs to the path.
            let root = out.strip_suffix('\n').unwrap_or(&out);
            return Ok((!root.is_empty()).then(|| (root.to_owned(), false)));
        }
        for (git_dir, entry) in [("--git-dir=.", "HEAD"), ("--git-dir=.git", ".git")] {
            if Path::new(cwd).join(entry).symlink_metadata().is_err() {
                continue;
            }
            let (code, out) = self.git(
                cwd,
                &[
                    git_dir,
                    "rev-parse",
                    "--is-bare-repository",
                    "--absolute-git-dir",
                ],
            )?;
            if code != 0 {
                continue;
            }
            // A checkout's `.git` folder has remotes but is not a project root.
            let found = out
                .split_once('\n')
                .filter(|(bare, _)| *bare == "true")
                .map(|(_, root)| root.strip_suffix('\n').unwrap_or(root));
            return Ok(found
                .filter(|root| !root.is_empty())
                .map(|root| (root.to_owned(), true)));
        }
        Ok(None)
    }

    /// An SSH remote is keyed by the host its ssh config alias points at. A dotted host
    /// may be a forge whose SSH endpoint has another name, so only GitHub replaces it.
    fn behind_alias(&self, url: &str) -> String {
        let trimmed = url.trim();
        let over_ssh = trimmed.to_lowercase().starts_with("ssh://")
            || matches(&SCP_WITH_USER, trimmed)
            || scp_host_without_user(trimmed).is_some();
        let resolved = || {
            let parts = captures(&SSH_REMOTE, trimmed)?;
            let (scheme, user, host, rest) = (&parts[1], &parts[2], &parts[3], &parts[4]);
            if host.eq_ignore_ascii_case("github.com") {
                return None;
            }
            let config = (self.ssh)(&format!("{user}{host}"))?;
            let name = config
                .lines()
                .find_map(|line| line.strip_prefix("hostname "))?
                .trim()
                .to_lowercase();
            let usable = matches(&SSH_HOST, &name)
                && !matches(&IPV4, &name)
                && name != host.to_lowercase()
                && (!host.contains('.') || name == "github.com");
            usable.then(|| format!("{scheme}{user}{name}{rest}"))
        };
        over_ssh
            .then(resolved)
            .flatten()
            .unwrap_or_else(|| url.to_owned())
    }

    fn read(&self, cwd: &str) -> Result<Option<RepositoryIdentity>, Unavailable> {
        let Some((root, bare)) = self.root(cwd)? else {
            return Ok(None);
        };
        let run = |args: &[&str]| {
            let mut all = if bare {
                vec!["--git-dir=."]
            } else {
                Vec::new()
            };
            all.extend_from_slice(args);
            self.git(&root, &all)
        };
        let (code, listed) = run(&["remote", "-v"])?;
        if code != 0 {
            return Err(Unavailable);
        }
        // Exits 1 when no key matches.
        let filter = r"^(vanish\.(primaryremote|mirrorremote)|remote\..*\.(url|gh-resolved)|include(if\..*)?\.path)$";
        let config = match run(&["config", "--get-regexp", filter])? {
            (0, out) => out,
            (1, out) if out.is_empty() => out,
            _ => return Err(Unavailable),
        };
        // Only a clone-local choice counts, including in its linked worktrees.
        let selected = if config.lines().any(|line| line.starts_with("vanish.")) {
            let (code, local) = run(&homes::EXPLICIT_CONFIG_ARGS)?;
            if code != 0 && !(code == 1 && local.is_empty()) {
                return Err(Unavailable);
            }
            let Ok(primary) = homes::explicit_primary_from_config(Path::new(&root), &local) else {
                return Ok(None);
            };
            primary
        } else {
            None
        };
        // From Git 2.46 an empty value clears the URLs before it.
        let clears = config.lines().any(|line| matches(&EMPTY_URL, line))
            && run(&["version"]).is_ok_and(|(_, out)| {
                captures(&VERSION, &out).is_some_and(|v| {
                    (v[1].parse::<u32>().ok(), v[2].parse::<u32>().ok()) >= (Some(2), Some(46))
                })
            });
        // Git fetches from the first of several configured URLs.
        let mut configured: HashMap<&str, &str> = HashMap::new();
        for line in config.lines() {
            let Some(found) = captures(&CONFIGURED_URL, line) else {
                continue;
            };
            let name = found.get(1).map_or("", |m| m.as_str());
            match found
                .get(2)
                .map(|m| m.as_str())
                .filter(|url| !url.is_empty())
            {
                Some(url) => {
                    configured.entry(name).or_insert(url);
                }
                None if clears => {
                    configured.remove(name);
                }
                None => {}
            }
        }
        if let Some(name) = selected.as_deref() {
            // Use the effective fetch address of the chosen remote.
            configured.remove(name);
        }
        let remotes = fetch_urls(&listed, &configured);
        let Some((name, url)) = primary_remote(&remotes, &config, selected.as_deref()) else {
            return Ok(None);
        };
        let key_url = self.behind_alias(url);
        let origin_key_url = remotes.get("origin").map(|origin| {
            if origin == url {
                key_url.clone()
            } else {
                self.behind_alias(origin)
            }
        });
        Ok(identity_of(
            &remotes,
            name,
            url,
            &key_url,
            origin_key_url.as_deref(),
            &root,
        ))
    }

    /// What the last look found, however old, without asking Git; `None` when nobody looked.
    #[must_use]
    pub fn known(&self, cwd: &str) -> Option<Option<RepositoryIdentity>> {
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.get(cwd).map(|found| found.identity.clone())
    }

    /// Whether the last answer is still within its lifetime, without touching disk.
    #[must_use]
    pub fn is_fresh(&self, cwd: &str) -> bool {
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache
            .get(cwd)
            .is_some_and(|found| found.until > Instant::now())
    }

    /// Pin exactly the current projects. Return each folder that needs Git once.
    #[must_use]
    pub fn track_projects<'a>(&self, roots: impl Iterator<Item = &'a str>) -> Vec<String> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let mut previous = std::mem::take(&mut cache.projects);
        let mut stale = Vec::new();
        let now = Instant::now();
        for root in roots {
            if cache.projects.contains_key(root) {
                continue;
            }
            let project = previous.remove(root).unwrap_or_else(|| Project {
                current: cache.recent.remove(root),
                shown: None,
            });
            if project
                .current
                .as_ref()
                .is_none_or(|answer| answer.until <= now)
            {
                stale.push(root.to_owned());
            }
            cache.projects.insert(root.to_owned(), project);
        }
        stale
    }

    /// Show completed lookups to all shells together. No answer from Git leaves the old one.
    #[must_use]
    pub fn publish_projects(&self) -> bool {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let mut changed = false;
        for Project { current, shown } in cache.projects.values_mut() {
            if let Some(answer) = current
                && shown.as_ref().is_none_or(|old| !Arc::ptr_eq(old, answer))
            {
                changed |= shown
                    .as_ref()
                    .is_none_or(|old| old.identity != answer.identity);
                *shown = Some(Arc::clone(answer));
            }
        }
        changed
    }

    /// The published answer, distinguishing an unknown folder from a known missing repository.
    #[must_use]
    pub fn project(&self, cwd: &str) -> Option<Option<RepositoryIdentity>> {
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        Some(cache.projects.get(cwd)?.shown.as_ref()?.identity.clone())
    }

    /// The next answer for `cwd` comes from Git.
    pub fn invalidate(&self, cwd: &str) {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.invalidations = cache.invalidations.wrapping_add(1);
        if let Some(project) = cache.projects.get_mut(cwd) {
            project.current = None;
        } else {
            cache.recent.remove(cwd);
        }
    }

    /// A short-lived hint for the list of potential move destinations.
    ///
    /// # Errors
    /// If Git did not answer.
    pub fn for_picker(&self, cwd: &str) -> Result<Option<RepositoryIdentity>, Unavailable> {
        self.lookup(cwd, false, true)
    }

    /// The repository of `cwd`, or `None` outside one and without a remote. `refresh`
    /// asks Git again.
    pub fn resolve(
        &self,
        cwd: &str,
        refresh: bool,
    ) -> Result<Option<RepositoryIdentity>, Unavailable> {
        self.lookup(cwd, refresh, false)
    }

    fn lookup(
        &self,
        cwd: &str,
        refresh: bool,
        picker: bool,
    ) -> Result<Option<RepositoryIdentity>, Unavailable> {
        let config = config_stamp(cwd);
        let invalidations = {
            let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if !refresh
                && let Some(found) = cache.get(cwd).filter(|found| found.until > Instant::now())
            {
                let unchanged = config.is_some() && found.config == config;
                let usable = if picker {
                    unchanged
                        && found
                            .picker
                            .is_some_and(|at| at.elapsed() < Duration::from_secs(10))
                } else {
                    unchanged || found.identity.is_none()
                };
                if usable {
                    return Ok(found.identity.clone());
                }
            }
            cache.invalidations
        };
        let identity = self.read(cwd)?;
        if config.is_some() && config_stamp(cwd) != config {
            return Err(Unavailable);
        }
        let ttl = if identity.is_some() {
            FOUND_TTL
        } else {
            MISSING_TTL
        };
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        // A remote change can race an older read. Its discovery pass will ask again.
        if cache.invalidations != invalidations {
            return Ok(identity);
        }
        cache.insert(
            cwd,
            Cached {
                identity: identity.clone(),
                until: Instant::now() + ttl,
                config,
                picker: picker.then(Instant::now),
            },
        );
        Ok(identity)
    }
}
