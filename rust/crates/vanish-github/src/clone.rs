//! Cloning a repository: looking it up, running `git clone` with progress and tracking it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use vanish_git::driver::classify_git_failure;
use vanish_git::{GitCommand, GitFailureReason};

use crate::api::interactive;
use crate::error::{Error, Result};
use crate::limits::lock;
use crate::repo;
use crate::source::SourceControl;
use crate::time;
use crate::value::trimmed;

/// Git prints nothing while a Git LFS object downloads.
const LFS_POLL: Duration = Duration::from_secs(2);
/// Git prints nothing while a transfer waits on the network, so a silent clone says so.
const STALL_AFTER: Duration = Duration::from_secs(20);
const DONE_RETENTION: Duration = Duration::from_secs(30);
const DETAIL_LENGTH: usize = 200;
const ERROR_LENGTH: usize = 1_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Auto,
    Https,
    Ssh,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryInfo {
    pub provider: &'static str,
    pub name_with_owner: String,
    pub url: String,
    pub ssh_url: String,
}

/// Either `repository` (looked up by its CLI) or `remote_url` (cloned as it is).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CloneInput {
    pub repository: Option<String>,
    pub remote_url: Option<String>,
    pub destination_path: String,
    pub protocol: Protocol,
}

/// A checked destination and the URL to clone into it.
#[derive(Debug, Clone)]
pub struct ClonePreparation {
    pub destination: PathBuf,
    /// Without credentials, for showing and storing.
    pub remote_url: String,
    clone_url: String,
    protocol: Protocol,
    pub repository: Option<RepositoryInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CloneStage {
    Connecting,
    Counting,
    Receiving,
    Resolving,
    Checkout,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CloneProgress {
    pub stage: CloneStage,
    pub percent: Option<u8>,
    pub detail: Option<String>,
}

/// One line of `git clone --progress`, with each bare-CR redraw as its own line.
#[must_use]
pub fn parse_progress_line(line: &str) -> Option<CloneProgress> {
    const STAGES: [(&str, CloneStage); 8] = [
        ("remote: Enumerating objects", CloneStage::Counting),
        ("remote: Counting objects", CloneStage::Counting),
        ("remote: Compressing objects", CloneStage::Counting),
        ("Receiving objects", CloneStage::Receiving),
        ("Resolving deltas", CloneStage::Resolving),
        ("Updating files", CloneStage::Checkout),
        ("Checking out files", CloneStage::Checkout),
        ("Filtering content", CloneStage::Checkout),
    ];
    let line = line.trim();
    let stage = STAGES
        .iter()
        .find(|(prefix, _)| line.starts_with(prefix))?
        .1;
    let bare = CloneProgress {
        stage,
        percent: None,
        detail: None,
    };
    let counted = || {
        let (head, rest) = line.split_once('%')?;
        let digits = head.len() - head.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (before, percent) = head.split_at(head.len() - digits);
        before.trim_end().strip_suffix(':')?;
        let rest = rest.trim_start().strip_prefix('(')?;
        let (counts, tail) = rest.split_once(')')?;
        let (done, total) = counts.split_once('/')?;
        let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        (number(done) && number(total)).then_some((percent.parse::<u64>().ok()?, tail))
    };
    let Some((percent, tail)) = counted() else {
        return Some(bare);
    };
    let mut tail = tail.trim_end();
    tail = tail.strip_suffix(", done.").unwrap_or(tail).trim_end();
    if !tail.is_empty() && !tail.starts_with(',') {
        return Some(bare);
    }
    let detail = tail.get(1..).unwrap_or_default().trim();
    Some(CloneProgress {
        stage,
        percent: Some(u8::try_from(percent.min(100)).unwrap_or(100)),
        detail: (!detail.is_empty() && detail != "done.").then(|| detail.to_owned()),
    })
}

fn lfs_progress(bytes: u64, percent: Option<u8>) -> CloneProgress {
    #[expect(clippy::cast_precision_loss, reason = "shown with two decimals")]
    let bytes_f = bytes as f64;
    let size = if bytes >= 1 << 30 {
        format!("{:.2} GiB", bytes_f / f64::from(1 << 30))
    } else {
        format!("{:.1} MiB", bytes_f / f64::from(1 << 20))
    };
    CloneProgress {
        stage: CloneStage::Checkout,
        percent,
        detail: Some(format!("Downloading Git LFS objects: {size} in progress")),
    }
}

/// Removes logins and query strings from every URL in `text`.
#[must_use]
pub fn redact_url_credentials(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let Some(at) = word.find("://") else {
                return word.to_owned();
            };
            let (scheme, rest) = word.split_at(at + 3);
            let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let (authority, path) = rest.split_at(authority_end);
            let authority = authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host);
            let path = match path.find('?') {
                // Keeps a closing quote and what follows it.
                Some(query) => {
                    let after = &path[query..];
                    let end = after.rfind(['\'', '"']).map_or("", |quote| &after[quote..]);
                    format!("{}{end}", &path[..query])
                }
                None => path.to_owned(),
            };
            format!("{scheme}{authority}{path}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn redact_remote_url(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed)
            if !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some() =>
        {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.set_query(None);
            parsed.to_string()
        }
        _ => url.to_owned(),
    }
}

/// The same repository over the other protocol.
fn over(url: &str, protocol: Protocol) -> Option<String> {
    let normalized = vanish_git::remote_url::normalize_git_remote_url(url);
    let (host, path) = normalized.split_once('/')?;
    // The key is lower-cased; take the path as the URL spells it.
    let trimmed = url.trim_end_matches('/');
    let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    let path = trimmed
        .len()
        .checked_sub(path.len())
        .and_then(|at| trimmed.get(at..))
        .unwrap_or(path);
    Some(match protocol {
        Protocol::Ssh => format!("git@{host}:{path}.git"),
        _ => format!("https://{host}/{path}.git"),
    })
}

fn sentence(text: &str) -> String {
    if text.ends_with(['.', '!', '?']) {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

/// `~` and relative paths as the server resolves them.
fn destination(path: &str) -> Result<PathBuf> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(Error::failed("Choose a destination path before cloning."));
    }
    let home = std::env::home_dir();
    let expanded = match (trimmed.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(trimmed),
    };
    std::path::absolute(expanded).map_err(|error| Error::failed(error.to_string()))
}

struct CloneFailure {
    detail: String,
    reason: Option<GitFailureReason>,
}

/// The progress of one clone: its last lines for the error, and the caller's listener.
struct Watch<'a> {
    line: Vec<u8>,
    tail: Vec<String>,
    filter_percent: Option<u8>,
    listener: &'a mut (dyn FnMut(CloneProgress) + Send),
}

impl Watch<'_> {
    fn take(&mut self, chunk: &[u8]) {
        for &byte in chunk {
            if byte == b'\n' || byte == b'\r' {
                self.finish_line();
            } else if self.line.len() < 4_096 {
                self.line.push(byte);
            }
        }
    }

    fn finish_line(&mut self) {
        let bytes = std::mem::take(&mut self.line);
        let line = String::from_utf8_lossy(&bytes);
        if let Some(progress) = parse_progress_line(&line) {
            if line.trim_start().starts_with("Filtering content") {
                self.filter_percent = progress.percent;
            }
            (self.listener)(progress);
            return;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Cloning into") {
            return;
        }
        self.tail.push(redact_url_credentials(trimmed));
        if self.tail.len() > 4 {
            self.tail.remove(0);
        }
    }
}

async fn lfs_bytes(destination: &Path) -> u64 {
    let Ok(mut entries) = tokio::fs::read_dir(destination.join(".git/lfs/incomplete")).await else {
        return 0;
    };
    let mut total = 0;
    while let Ok(Some(entry)) = entries.next_entry().await {
        total += entry.metadata().await.map_or(0, |meta| meta.len());
    }
    total
}

impl SourceControl {
    /// Where to clone a repository from, by `owner/name`, `host/owner/name` or its URL.
    ///
    /// # Errors
    /// When it is not a repository name, or the provider cannot show it.
    pub async fn lookup_repository(&self, repository: &str) -> Result<RepositoryInfo> {
        let parsed = repo::parse_selector(repository, "github.com");
        let locator = match parsed {
            Some(known) if repo::is_github_host(&known.host) => known,
            _ => self
                .providers
                .gitea
                .locate(repository.trim())
                .await
                .ok_or_else(|| {
                    Error::failed(
                        "Use owner/name on GitHub or the repository URL of a signed-in instance.",
                    )
                })?,
        };
        let found = interactive(
            self.providers
                .repository(&locator.host, &locator.name_with_owner()),
        )
        .await?;
        let read = |key| {
            trimmed(&found, key).ok_or(Error::Read {
                operation: "repository",
            })
        };
        let gitea = repo::is_gitea(&locator.host);
        let ssh_url = if gitea {
            // An instance can have SSH disabled or advertise an address that
            // this CLI account doesn't own. Leave those clones on HTTP(S).
            let ssh = trimmed(&found, "ssh_url").unwrap_or_default();
            if (ssh.starts_with("git@") || ssh.starts_with("ssh://git@"))
                && !ssh.contains(['?', '#', '%', '\\'])
                && !ssh.chars().any(|c| c.is_control() || c.is_whitespace())
                && ssh.matches('@').count() == 1
                && self.providers.gitea.locate(&ssh).await.as_ref() == Some(&locator)
            {
                ssh
            } else {
                String::new()
            }
        } else {
            read("ssh_url")?
        };
        Ok(RepositoryInfo {
            provider: if gitea { "gitea" } else { "github" },
            name_with_owner: read("full_name")?,
            url: read("html_url")?,
            ssh_url,
        })
    }

    /// Checks the destination, creating its parent, and settles the URL to clone.
    ///
    /// # Errors
    /// When the destination cannot take a clone or the repository cannot be looked up.
    pub async fn prepare_clone(&self, input: &CloneInput) -> Result<ClonePreparation> {
        let destination = destination(&input.destination_path)?;
        match tokio::fs::read_dir(&destination).await {
            Ok(mut entries) => {
                if entries.next_entry().await.ok().flatten().is_some() {
                    return Err(Error::failed(
                        "Destination path already exists and is not empty.",
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Some(parent) = destination.parent() {
                    tokio::fs::create_dir_all(parent)
                        .await
                        .map_err(|error| Error::failed(error.to_string()))?;
                }
            }
            Err(_) => {
                return Err(Error::failed(
                    "Destination path already exists and is not a directory.",
                ));
            }
        }
        let mut repository = None;
        let mut remote_url = input.remote_url.as_deref().map(|url| url.trim().to_owned());
        if let Some(name) = input.repository.as_deref().filter(|name| !name.is_empty()) {
            let found = self.lookup_repository(name).await?;
            remote_url = Some(match input.protocol {
                Protocol::Https => found.url.clone(),
                Protocol::Auto if found.provider == "gitea" && found.ssh_url.is_empty() => {
                    found.url.clone()
                }
                Protocol::Ssh if found.ssh_url.is_empty() => {
                    return Err(Error::failed(
                        "The signed-in instance has no matching SSH address. Use HTTPS or check gt config get ssh_host.",
                    ));
                }
                Protocol::Ssh | Protocol::Auto => found.ssh_url.clone(),
            });
            repository = Some(found);
        }
        let Some(clone_url) = remote_url.filter(|url| !url.is_empty()) else {
            return Err(Error::failed(
                "Enter a repository path or clone URL before cloning.",
            ));
        };
        Ok(ClonePreparation {
            remote_url: redact_remote_url(&clone_url),
            destination,
            clone_url,
            protocol: input.protocol,
            repository,
        })
    }

    async fn clone_once(
        &self,
        destination: &Path,
        url: &str,
        over_ssh_fallback: bool,
        listener: &mut (dyn FnMut(CloneProgress) + Send),
        cancel: &CancellationToken,
    ) -> Result<(), CloneFailure> {
        let plain = |detail: String| CloneFailure {
            detail,
            reason: None,
        };
        let (Some(parent), Some(name)) = (destination.parent(), destination.file_name()) else {
            return Err(plain("The repository could not be cloned.".to_owned()));
        };
        // Git reads `scheme://host?query` as part of the host.
        let url = match url.split_once("://") {
            Some((scheme, rest))
                if rest
                    .find('?')
                    .is_some_and(|q| !rest[..q].contains(['/', '#'])) =>
            {
                format!("{scheme}://{}", rest.replacen('?', "/?", 1))
            }
            _ => url.to_owned(),
        };
        let mut command = GitCommand::new("GitHub.cloneRepository", parent)
            .args(["clone", "--progress", "--", &url])
            .arg(name)
            .env("GIT_PROGRESS_DELAY", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LANGUAGE", "C")
            .max_output(256 * 1024)
            .allow_failure()
            // Only cancelling ends it.
            .timeout(Duration::from_secs(24 * 60 * 60));
        if over_ssh_fallback {
            command = command
                .env("SSH_ASKPASS", "")
                .env("SSH_ASKPASS_REQUIRE", "never");
        }
        let watch = Mutex::new(Watch {
            line: Vec::new(),
            tail: Vec::new(),
            filter_percent: None,
            listener,
        });
        let held = || watch.lock().unwrap_or_else(PoisonError::into_inner);
        let mut sink = |_, chunk: &[u8]| held().take(chunk);
        let run = self.git.run_streaming(command, &mut sink, cancel);
        let poll = async {
            let mut previous = 0;
            loop {
                tokio::time::sleep(LFS_POLL).await;
                let current = lfs_bytes(destination).await;
                if current > 0 && current != previous {
                    let mut watch = held();
                    let progress = lfs_progress(current, watch.filter_percent);
                    (watch.listener)(progress);
                }
                previous = current;
            }
        };
        let output = tokio::select! {
            output = run => output,
            () = poll => return Err(plain("The repository could not be cloned.".to_owned())),
        };
        match output {
            Ok(output) if output.exit_code == 0 => Ok(()),
            output => {
                let mut watch = held();
                watch.finish_line();
                let detail = if watch.tail.is_empty() {
                    "The repository could not be cloned.".to_owned()
                } else {
                    watch.tail.join(" ")
                };
                let reason = output
                    .ok()
                    .and_then(|out| classify_git_failure(&out.stderr));
                Err(CloneFailure { detail, reason })
            }
        }
    }

    /// Clones, trying the other protocol once when the credentials of the first are refused.
    /// Returns the URL that worked, without credentials.
    pub async fn run_clone(
        &self,
        prepared: &ClonePreparation,
        listener: &mut (dyn FnMut(CloneProgress) + Send),
        cancel: &CancellationToken,
    ) -> Result<String> {
        let url = &prepared.clone_url;
        let repository = prepared.repository.as_ref();
        let lower = url.to_ascii_lowercase();
        let fallback = if repo::is_ssh_url(url) {
            (prepared.protocol != Protocol::Ssh)
                .then(|| match repository {
                    Some(found) if found.ssh_url == *url => Some(found.url.clone()),
                    _ => over(url, Protocol::Https),
                })
                .flatten()
                .map(|other| (other, false))
        } else if lower.starts_with("https://")
            && prepared.protocol != Protocol::Https
            && prepared.remote_url == *url
            && repo::api_host_for_remote(url).is_some()
        {
            over(url, Protocol::Ssh).map(|other| (other, true))
        } else {
            None
        };
        let first = self
            .clone_once(&prepared.destination, url, false, listener, cancel)
            .await;
        let result = match (first, fallback) {
            (Ok(()), _) => Ok(prepared.remote_url.clone()),
            (Err(primary), Some((other, to_ssh)))
                if primary.reason == Some(GitFailureReason::AuthenticationFailed)
                    || (!to_ssh && primary.reason == Some(GitFailureReason::HostKeyUnverified)) =>
            {
                match self
                    .clone_once(&prepared.destination, &other, to_ssh, listener, cancel)
                    .await
                {
                    Ok(()) => Ok(redact_remote_url(&other)),
                    Err(second) if to_ssh => Err(Error::failed(format!(
                        "{} Cloning over SSH instead also failed: {} Run `gh auth setup-git` on the server or add an SSH key to your GitHub account, then retry.",
                        sentence(&primary.detail),
                        sentence(&second.detail)
                    ))),
                    Err(second) => Err(Error::failed(format!(
                        "{} Cloning over HTTPS instead also failed: {}",
                        primary.detail, second.detail
                    ))),
                }
            }
            (Err(primary), _) => Err(Error::failed(primary.detail)),
        };
        if result.is_ok() {
            self.driver.invalidate_refs(&prepared.destination).await;
        }
        result
    }

    /// Empties the destination of a clone that did not finish.
    ///
    /// # Errors
    /// When it holds files that are not from a clone, or cannot be removed.
    pub async fn discard_clone(&self, path: &str) -> Result<()> {
        let destination = destination(path)?;
        let inspect = |_| Error::failed("The clone destination could not be inspected.");
        let mut names = Vec::new();
        match tokio::fs::read_dir(&destination).await {
            Ok(mut entries) => {
                while let Some(entry) = entries.next_entry().await.map_err(inspect)? {
                    names.push(entry.file_name());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(inspect(error)),
        }
        if !names.is_empty() && !names.iter().any(|name| name == ".git") {
            return Err(Error::failed(
                "Destination path contains files that are not from the clone.",
            ));
        }
        for attempt in 0..=5 {
            let removed = match tokio::fs::remove_dir_all(&destination).await {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => tokio::fs::create_dir_all(&destination).await,
            };
            if removed.is_ok() {
                return Ok(());
            }
            // A killed git may hold its files for a moment on Windows.
            if attempt < 5 {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        Err(Error::failed("The partial clone could not be removed."))
    }
}

/// What a clone in progress, or one that just ended, shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneSnapshot {
    pub project_id: String,
    pub remote_url: String,
    pub destination_path: String,
    pub repository: Option<RepositoryInfo>,
    pub phase: ClonePhase,
    pub stage: CloneStage,
    pub percent: Option<u8>,
    pub detail: Option<String>,
    pub stalled: bool,
    pub error: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
    /// Higher is newer.
    pub sequence: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ClonePhase {
    Running,
    Done,
    Failed,
    Cancelled,
}

/// Run after a successful clone, with the project's id and before "done" is published.
pub type OnCloned = Arc<dyn Fn(String) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

struct Tracked {
    snapshot: CloneSnapshot,
    prepared: ClonePreparation,
    on_cloned: OnCloned,
    running: Option<(CancellationToken, JoinHandle<()>)>,
}

#[derive(Default)]
struct Entries {
    by_project: HashMap<String, Tracked>,
    sequence: u64,
}

/// The clones of new projects. Clones of this value share them.
#[derive(Clone)]
pub struct CloneTracker {
    source: SourceControl,
    entries: Arc<Mutex<Entries>>,
    changes: Arc<watch::Sender<Vec<CloneSnapshot>>>,
    /// One action at a time, so that a retry cannot race a clone in the same folder.
    actions: Arc<tokio::sync::Mutex<()>>,
}

fn clamp(text: &str, length: usize) -> String {
    match text.char_indices().nth(length) {
        None => text.to_owned(),
        Some(_) => {
            let head: String = text.chars().take(length - 1).collect();
            format!("{head}…")
        }
    }
}

impl CloneTracker {
    #[must_use]
    pub fn new(source: SourceControl) -> Self {
        Self {
            source,
            entries: Arc::default(),
            changes: Arc::default(),
            actions: Arc::default(),
        }
    }

    /// The list of clones, now and after every change.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Vec<CloneSnapshot>> {
        self.changes.subscribe()
    }

    #[must_use]
    pub fn get(&self, project_id: &str) -> Option<CloneSnapshot> {
        let entries = lock(&self.entries);
        entries
            .by_project
            .get(project_id)
            .map(|t| t.snapshot.clone())
    }

    fn publish(&self, entries: &Entries) {
        let all = entries.by_project.values().map(|t| t.snapshot.clone());
        self.changes.send_replace(all.collect());
    }

    fn update(&self, project_id: &str, change: impl FnOnce(&mut CloneSnapshot)) {
        let mut entries = lock(&self.entries);
        entries.sequence += 1;
        let sequence = entries.sequence;
        if let Some(tracked) = entries.by_project.get_mut(project_id) {
            change(&mut tracked.snapshot);
            tracked.snapshot.sequence = sequence;
            self.publish(&entries);
        }
    }

    /// Takes the destination for `project_id`, so that the project can be created before the
    /// clone starts. [`Self::start`] or [`Self::discard`] has to follow.
    ///
    /// # Errors
    /// When a clone into the same folder, or for the same project, is running.
    pub fn claim(
        &self,
        project_id: &str,
        prepared: ClonePreparation,
        on_cloned: OnCloned,
    ) -> Result<()> {
        let destination_path = prepared.destination.to_string_lossy().into_owned();
        let mut entries = lock(&self.entries);
        let overlaps = |id: &String, tracked: &Tracked| {
            id == project_id || tracked.prepared.destination == prepared.destination
        };
        if entries
            .by_project
            .iter()
            .any(|(id, t)| overlaps(id, t) && t.snapshot.phase == ClonePhase::Running)
        {
            return Err(Error::failed(
                "A clone into this destination is already in progress.",
            ));
        }
        // A failed or cancelled clone left nothing behind, so a new one takes its place.
        entries.by_project.retain(|id, t| !overlaps(id, t));
        entries.sequence += 1;
        let snapshot = CloneSnapshot {
            project_id: project_id.to_owned(),
            remote_url: prepared.remote_url.clone(),
            destination_path,
            repository: prepared.repository.clone(),
            phase: ClonePhase::Running,
            stage: CloneStage::Connecting,
            percent: None,
            detail: None,
            stalled: false,
            error: None,
            started_at: time::iso(time::now_ms()),
            ended_at: None,
            sequence: entries.sequence,
        };
        let tracked = Tracked {
            snapshot,
            prepared,
            on_cloned,
            running: None,
        };
        entries.by_project.insert(project_id.to_owned(), tracked);
        Ok(())
    }

    /// Hands a claim to the project that already owns the folder: a failed clone's project still
    /// does after a restart forgot the clone.
    pub fn move_claim(&self, from: &str, to: &str) -> bool {
        let mut entries = lock(&self.entries);
        if entries.by_project.contains_key(to) {
            return false;
        }
        let Some(mut tracked) = entries.by_project.remove(from) else {
            return false;
        };
        to.clone_into(&mut tracked.snapshot.project_id);
        entries.by_project.insert(to.to_owned(), tracked);
        true
    }

    /// Starts the claimed clone.
    pub fn start(&self, project_id: &str) {
        let mut entries = lock(&self.entries);
        let Some(tracked) = entries.by_project.get_mut(project_id) else {
            return;
        };
        let cancel = CancellationToken::new();
        let task = self.clone().run(
            project_id.to_owned(),
            tracked.prepared.clone(),
            tracked.on_cloned.clone(),
            cancel.clone(),
        );
        tracked.running = Some((cancel, tokio::spawn(task)));
        self.publish(&entries);
    }

    async fn run(
        self,
        project_id: String,
        prepared: ClonePreparation,
        on_cloned: OnCloned,
        cancel: CancellationToken,
    ) {
        let pulse = Notify::new();
        let mut listener = |progress: CloneProgress| {
            pulse.notify_one();
            self.update(&project_id, |snapshot| {
                snapshot.stage = progress.stage;
                snapshot.percent = progress.percent;
                snapshot.detail = progress.detail.map(|d| clamp(&d, DETAIL_LENGTH));
                snapshot.stalled = false;
            });
        };
        let clone = self.source.run_clone(&prepared, &mut listener, &cancel);
        tokio::pin!(clone);
        let mut stalled = false;
        let result = loop {
            tokio::select! {
                result = &mut clone => break result,
                () = pulse.notified() => stalled = false,
                () = tokio::time::sleep(STALL_AFTER), if !stalled => {
                    stalled = true;
                    self.update(&project_id, |snapshot| snapshot.stalled = true);
                }
            }
        };
        match result {
            Ok(_) => {
                // Past this point a late cancel waits, sees "done" and keeps the checkout.
                on_cloned(project_id.clone()).await;
                self.finish(&project_id, ClonePhase::Done, None);
                self.forget_later(project_id.clone());
            }
            Err(_) if cancel.is_cancelled() => {
                self.finish(&project_id, ClonePhase::Cancelled, None);
            }
            Err(error) => {
                self.finish(&project_id, ClonePhase::Failed, Some(error.to_string()));
            }
        }
    }

    fn finish(&self, project_id: &str, phase: ClonePhase, error: Option<String>) {
        self.update(project_id, |snapshot| {
            snapshot.phase = phase;
            snapshot.ended_at = Some(time::iso(time::now_ms()));
            if phase == ClonePhase::Done {
                snapshot.percent = Some(100);
            }
            snapshot.stalled = false;
            snapshot.error = error.map(|error| clamp(&error, ERROR_LENGTH));
        });
    }

    fn forget_later(&self, project_id: String) {
        let tracker = self.clone();
        let done = self.get(&project_id).map(|snapshot| snapshot.sequence);
        tokio::spawn(async move {
            tokio::time::sleep(DONE_RETENTION).await;
            let mut entries = lock(&tracker.entries);
            let same = |t: &Tracked| Some(t.snapshot.sequence) == done;
            if entries.by_project.get(&project_id).is_some_and(same) {
                entries.by_project.remove(&project_id);
                tracker.publish(&entries);
            }
        });
    }

    /// Stops the running clone, if there is one, and waits for it.
    async fn stop(&self, project_id: &str) -> bool {
        let running = lock(&self.entries)
            .by_project
            .get_mut(project_id)
            .and_then(|tracked| tracked.running.take());
        let Some((cancel, task)) = running else {
            return false;
        };
        cancel.cancel();
        if let Err(error) = task.await {
            tracing::warn!(%error, "the clone task failed");
        }
        true
    }

    async fn discard_folder(&self, snapshot: &CloneSnapshot) -> Result<()> {
        self.source.discard_clone(&snapshot.destination_path).await
    }

    /// Interrupts a running clone and deletes the partial checkout.
    pub async fn cancel(&self, project_id: &str) -> bool {
        let _action = self.actions.lock().await;
        let running = self
            .get(project_id)
            .is_some_and(|s| s.phase == ClonePhase::Running);
        if !running || !self.stop(project_id).await {
            return false;
        }
        if let Some(after) = self.get(project_id).filter(|s| s.phase != ClonePhase::Done)
            && let Err(error) = self.discard_folder(&after).await
        {
            tracing::warn!(%error, "could not remove a cancelled clone");
        }
        true
    }

    /// Starts a failed or cancelled clone again.
    ///
    /// # Errors
    /// When the folder holds something that is not from the clone.
    pub async fn retry(&self, project_id: &str) -> Result<bool> {
        let _action = self.actions.lock().await;
        let ended =
            |s: &CloneSnapshot| matches!(s.phase, ClonePhase::Failed | ClonePhase::Cancelled);
        let Some(snapshot) = self.get(project_id).filter(ended) else {
            return Ok(false);
        };
        self.stop(project_id).await;
        self.discard_folder(&snapshot).await?;
        self.update(project_id, |snapshot| {
            snapshot.phase = ClonePhase::Running;
            snapshot.stage = CloneStage::Connecting;
            snapshot.percent = None;
            snapshot.detail = None;
            snapshot.stalled = false;
            snapshot.error = None;
            snapshot.started_at = time::iso(time::now_ms());
            snapshot.ended_at = None;
        });
        self.start(project_id);
        Ok(true)
    }

    /// Stops tracking and removes an unfinished checkout; for a project that goes away.
    pub async fn discard(&self, project_id: &str) {
        let _action = self.actions.lock().await;
        self.stop(project_id).await;
        // A complete checkout is the user's.
        if let Some(after) = self.get(project_id).filter(|s| s.phase != ClonePhase::Done)
            && let Err(error) = self.discard_folder(&after).await
        {
            tracing::warn!(%error, "could not remove an unfinished clone");
        }
        let mut entries = lock(&self.entries);
        entries.by_project.remove(project_id);
        self.publish(&entries);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_clone_progress() {
        let line = "Receiving objects:  42% (21/50), 1.20 MiB | 2.00 MiB/s";
        assert_eq!(
            parse_progress_line(line),
            Some(CloneProgress {
                stage: CloneStage::Receiving,
                percent: Some(42),
                detail: Some("1.20 MiB | 2.00 MiB/s".into()),
            })
        );
        assert_eq!(
            parse_progress_line("Resolving deltas: 100% (3/3), done.").and_then(|p| p.percent),
            Some(100)
        );
        assert_eq!(parse_progress_line("fatal: repository not found"), None);
    }

    #[test]
    fn hides_credentials_in_messages() {
        assert_eq!(
            redact_url_credentials(
                "fatal: unable to access 'https://me:pw@github.com/o/r?token=1': 403"
            ),
            "fatal: unable to access 'https://github.com/o/r': 403"
        );
    }
}
