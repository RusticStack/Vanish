//! Looking up, cloning and publishing repositories.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use vanish_git::driver::classify_git_failure;
use vanish_git::push::{PushOptions, PushState};
use vanish_git::{GitCommand, GitFailureReason};

use super::provider::CloneUrls;
use super::remotes;
use super::{Result, SourceControl, SourceError};

/// What `git clone` may take unless the caller says otherwise.
pub const CLONE_TIMEOUT: Duration = Duration::from_secs(120);
/// Git prints nothing while a Git LFS object downloads.
const LFS_POLL: Duration = Duration::from_secs(2);
const GENERIC: &str = "The source control operation could not be completed.";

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

impl From<CloneUrls> for RepositoryInfo {
    fn from(urls: CloneUrls) -> Self {
        Self {
            provider: "github",
            name_with_owner: urls.name_with_owner,
            url: urls.url,
            ssh_url: urls.ssh_url,
        }
    }
}

/// Either `repository` (looked up on GitHub) or `remote_url` (cloned as it is).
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishInput {
    pub cwd: PathBuf,
    /// `owner/name`, or a name under the signed-in account.
    pub repository: String,
    pub private: bool,
    #[serde(default)]
    pub remote_name: Option<String>,
    #[serde(default)]
    pub protocol: Protocol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum PublishStatus {
    #[serde(rename = "pushed")]
    Pushed,
    /// The repository has no commit yet, so there was nothing to push.
    #[serde(rename = "remote_added")]
    RemoteAdded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishResult {
    pub repository: RepositoryInfo,
    pub remote_name: String,
    pub remote_url: String,
    pub branch: String,
    pub status: PublishStatus,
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

fn failed(operation: &'static str, detail: impl Into<String>) -> SourceError {
    SourceError::Repository {
        operation,
        detail: detail.into(),
    }
}

/// `~` and relative paths as the server resolves them.
fn destination(path: &str) -> Result<PathBuf> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(failed(
            "cloneRepository",
            "Choose a destination path before cloning.",
        ));
    }
    let home = std::env::home_dir();
    let expanded = match (trimmed.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(trimmed),
    };
    std::path::absolute(expanded).map_err(|error| failed("cloneRepository", error.to_string()))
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
    /// Where to clone a repository from, by `owner/name`.
    pub async fn lookup_repository(
        &self,
        repository: &str,
        cwd: Option<&Path>,
    ) -> Result<RepositoryInfo> {
        crate::api::interactive(self.clone_urls(cwd, repository.trim()))
            .await
            .map(RepositoryInfo::from)
            .map_err(|failure| {
                // Only what was written for the person who typed the name is passed on.
                let shown = failure.detail == "Repositories are named owner/name."
                    || failure.detail.starts_with("Repository ");
                let detail = if shown {
                    failure.detail
                } else {
                    GENERIC.to_owned()
                };
                failed("lookupRepository", detail)
            })
    }

    /// Checks the destination, creating its parent, and settles the URL to clone.
    pub async fn prepare_clone(&self, input: &CloneInput) -> Result<ClonePreparation> {
        const OPERATION: &str = "cloneRepository";
        let destination = destination(&input.destination_path)?;
        match tokio::fs::read_dir(&destination).await {
            Ok(mut entries) => {
                if entries.next_entry().await.ok().flatten().is_some() {
                    return Err(failed(
                        OPERATION,
                        "Destination path already exists and is not empty.",
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Some(parent) = destination.parent() {
                    tokio::fs::create_dir_all(parent)
                        .await
                        .map_err(|error| failed(OPERATION, error.to_string()))?;
                }
            }
            Err(_) => {
                return Err(failed(
                    OPERATION,
                    "Destination path already exists and is not a directory.",
                ));
            }
        }
        let mut repository = None;
        let mut remote_url = input.remote_url.as_deref().map(|url| url.trim().to_owned());
        if let Some(name) = input.repository.as_deref().filter(|name| !name.is_empty()) {
            let found = self
                .lookup_repository(name, destination.parent())
                .await
                .map_err(|error| failed(OPERATION, error.detail()))?;
            remote_url = Some(match input.protocol {
                Protocol::Https => found.url.clone(),
                Protocol::Ssh | Protocol::Auto => found.ssh_url.clone(),
            });
            repository = Some(found);
        }
        let Some(clone_url) = remote_url.filter(|url| !url.is_empty()) else {
            return Err(failed(
                OPERATION,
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
        timeout: Option<Duration>,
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
        let mut command = GitCommand::new("SourceControlRepositoryService.cloneRepository", parent)
            .args(["clone", "--progress", "--", &url])
            .arg(name)
            .env("GIT_PROGRESS_DELAY", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LANGUAGE", "C")
            .max_output(256 * 1024)
            .allow_failure()
            // Cancellation and the timeout below end it.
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
        let cancel = cancel.child_token();
        let mut sink = |_, chunk: &[u8]| held().take(chunk);
        let run = self.git.run_streaming(command, &mut sink, &cancel);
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
        let limit = async {
            match timeout {
                Some(timeout) => tokio::time::sleep(timeout).await,
                None => std::future::pending().await,
            }
        };
        let output = tokio::select! {
            output = run => output,
            () = poll => return Err(plain("The repository could not be cloned.".to_owned())),
            () = limit => {
                cancel.cancel();
                let seconds = timeout.unwrap_or_default().as_secs();
                let shown = if seconds.is_multiple_of(60) && seconds > 0 {
                    format!("{}m", seconds / 60)
                } else {
                    format!("{seconds}s")
                };
                return Err(plain(format!("The clone timed out after {shown}.")));
            }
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
        timeout: Option<Duration>,
        listener: &mut (dyn FnMut(CloneProgress) + Send),
        cancel: &CancellationToken,
    ) -> Result<String> {
        const OPERATION: &str = "cloneRepository";
        let url = &prepared.clone_url;
        let repository = prepared.repository.as_ref();
        let lower = url.to_ascii_lowercase();
        let fallback = if remotes::is_ssh_url(url) {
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
            && remotes::api_host_for_remote(url).is_some()
        {
            over(url, Protocol::Ssh).map(|other| (other, true))
        } else {
            None
        };
        let first = self
            .clone_once(&prepared.destination, url, false, timeout, listener, cancel)
            .await;
        let result = match (first, fallback) {
            (Ok(()), _) => Ok(prepared.remote_url.clone()),
            (Err(primary), Some((other, to_ssh)))
                if primary.reason == Some(GitFailureReason::AuthenticationFailed)
                    || (!to_ssh && primary.reason == Some(GitFailureReason::HostKeyUnverified)) =>
            {
                match self
                    .clone_once(
                        &prepared.destination,
                        &other,
                        to_ssh,
                        timeout,
                        listener,
                        cancel,
                    )
                    .await
                {
                    Ok(()) => Ok(redact_remote_url(&other)),
                    Err(second) if to_ssh => Err(failed(
                        OPERATION,
                        format!(
                            "{} Cloning over SSH instead also failed: {} Run `gh auth setup-git` on the server or add an SSH key to your GitHub account, then retry.",
                            sentence(&primary.detail),
                            sentence(&second.detail)
                        ),
                    )),
                    Err(second) => Err(failed(
                        OPERATION,
                        format!(
                            "{} Cloning over HTTPS instead also failed: {}",
                            primary.detail, second.detail
                        ),
                    )),
                }
            }
            (Err(primary), _) => Err(failed(OPERATION, primary.detail)),
        };
        if result.is_ok() {
            self.driver.invalidate_refs(&prepared.destination).await;
        }
        result
    }

    /// Empties the destination of a clone that did not finish.
    pub async fn discard_clone(&self, path: &str) -> Result<()> {
        const OPERATION: &str = "discardClone";
        let destination = destination(path)?;
        let inspect = |_| failed(OPERATION, "The clone destination could not be inspected.");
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
            return Err(failed(
                OPERATION,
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
        Err(failed(OPERATION, "The partial clone could not be removed."))
    }

    /// Creates the repository on GitHub, adds it as a remote and pushes the current branch.
    pub async fn publish_repository(
        &self,
        input: &PublishInput,
        cancel: &CancellationToken,
    ) -> Result<PublishResult> {
        const OPERATION: &str = "publishRepository";
        let generic = || failed(OPERATION, GENERIC);
        let cwd = input.cwd.as_path();
        let urls =
            crate::api::interactive(self.create_repository(input.repository.trim(), input.private))
                .await
                .map_err(|_| generic())?;
        let remote_url = match input.protocol {
            Protocol::Https => urls.url.clone(),
            Protocol::Ssh | Protocol::Auto => urls.ssh_url.clone(),
        };
        let preferred = input
            .remote_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("origin");
        let remote_name = self
            .driver
            .ensure_remote(cwd, preferred, &remote_url, cancel)
            .await
            .map_err(|_| generic())?;
        let head = self.read_git(cwd, &["rev-parse", "--verify", "HEAD"]).await;
        let branch = self
            .read_git(cwd, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .await
            .trim()
            .to_owned();
        let repository = RepositoryInfo::from(urls.clone());
        if head.trim().is_empty() {
            return Ok(PublishResult {
                repository,
                remote_name,
                remote_url,
                branch: if branch.is_empty() {
                    "main".to_owned()
                } else {
                    branch
                },
                status: PublishStatus::RemoteAdded,
            });
        }
        let state = PushState {
            branch: Some(branch).filter(|branch| !branch.is_empty()),
            ..PushState::default()
        };
        let push = async || {
            let options = PushOptions {
                remote_name: Some(&remote_name),
                expected_branch: None,
            };
            self.commits
                .push_current_branch(cwd, &state, None, options, cancel)
                .await
                .map_err(|error| error.command_error().and_then(|error| error.reason))
        };
        let mut url = remote_url.clone();
        let mut pushed = push().await;
        let rejected = matches!(
            pushed,
            Err(Some(
                GitFailureReason::AuthenticationFailed | GitFailureReason::HostKeyUnverified
            ))
        );
        if rejected && input.protocol != Protocol::Ssh && url == urls.ssh_url {
            let command = GitCommand::new(
                "SourceControlRepositoryService.publishRepository.switchToHttps",
                cwd,
            )
            .args(["remote", "set-url", &remote_name, &urls.url]);
            if self.git.run(command, cancel).await.is_ok() {
                url.clone_from(&urls.url);
                pushed = push().await;
            }
        }
        match pushed {
            Ok(result) => Ok(PublishResult {
                repository,
                remote_name,
                remote_url: url,
                branch: result.branch,
                status: PublishStatus::Pushed,
            }),
            Err(reason) => Err(failed(
                OPERATION,
                push_failure(&urls, &remote_name, url == urls.ssh_url, reason),
            )),
        }
    }
}

/// Fixed text and GitHub's URLs, because git's own output can carry credentials.
fn push_failure(
    urls: &CloneUrls,
    remote: &str,
    ssh: bool,
    reason: Option<GitFailureReason>,
) -> String {
    let created = format!(
        "Created {} and added it as remote \"{remote}\", but the push failed",
        urls.name_with_owner
    );
    let switch = format!("git remote set-url {remote} {}", urls.url);
    match reason {
        Some(GitFailureReason::AuthenticationFailed) if ssh => format!(
            "{created} because SSH authentication was rejected. Add an SSH key to your account, or switch the remote to HTTPS with \"{switch}\", then push again."
        ),
        Some(GitFailureReason::AuthenticationFailed) => format!(
            "{created} because Git could not authenticate. Check your Git credentials, then push again."
        ),
        Some(GitFailureReason::HostKeyUnverified) => format!(
            "{created} because the host's SSH key is not trusted yet. Verify it by connecting once with ssh, or switch the remote to HTTPS with \"{switch}\", then push again."
        ),
        _ => format!("{created}. Fix the problem, then push again."),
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
