//! The background fetch that keeps a branch's upstream current, without ever leaving a partial
//! download in the repository or running the repository's hooks.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{Semaphore, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::exec::{Call, trim_ascii};
use super::{
    Bounded, CACHE_CAPACITY, Cache, Status, checkout_of, environment_keys, git_dir_args, lock,
};
use crate::error::GitCommandError;

const REFRESH_INTERVAL: Duration = Duration::from_secs(15);
const REFRESH_TIMEOUT: Duration = Duration::from_secs(5);
const HOOK_START_TIMEOUT: Duration = Duration::from_secs(10);
const FETCH_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const REMOTE_HEAD_INTERVAL: Duration = Duration::from_secs(5 * 60);
const FAILURE_BASE_COOLDOWN: Duration = Duration::from_secs(30);
const FAILURE_MAX_COOLDOWN: Duration = Duration::from_secs(15 * 60);
const REPACK_INTERVAL: Duration = Duration::from_secs(60 * 60);
const REPACK_FAILURE_COOLDOWN: Duration = Duration::from_secs(24 * 60 * 60);
const REPACK_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const PACK_LIMIT: u64 = 50;
const LOOSE_LIMIT: u64 = 6_700;
const FETCH_PROCESSES: usize = 4;

const FETCH_OPERATION: &str = "GitVcsDriver.fetchRemoteForStatus";

type Key = (PathBuf, String);
type Env = Vec<(OsString, Option<OsString>)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Queued,
    Running,
    /// A pull took this fetch over before it started.
    Claimed,
}

struct Pending {
    phase: Mutex<Phase>,
    claimed: CancellationToken,
    /// What the pull that claimed the fetch achieved.
    finished: watch::Sender<Option<bool>>,
    /// Whether the fetch succeeded, once its task ends.
    done: watch::Sender<Option<bool>>,
}

/// A queued background fetch a pull now stands in for. Dropping it unfinished makes the fetch
/// run after all.
#[must_use]
pub struct FetchClaim {
    pending: Arc<Pending>,
}

impl std::fmt::Debug for FetchClaim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchClaim").finish_non_exhaustive()
    }
}

impl FetchClaim {
    /// `fetched_all` when every remote-tracking ref of the remote is now current.
    pub fn finish(self, fetched_all: bool) {
        self.pending.finished.send_replace(Some(fetched_all));
    }
}

impl Drop for FetchClaim {
    fn drop(&mut self) {
        self.pending
            .finished
            .send_if_modified(|outcome| outcome.get_or_insert(false) == &false);
    }
}

pub(super) struct State {
    fresh: Cache<Key, bool>,
    failures: Mutex<Bounded<Key, (u32, Instant)>>,
    pending: Mutex<HashMap<Key, Arc<Pending>>>,
    processes: Semaphore,
    head_refreshed: Mutex<Bounded<Key, Instant>>,
    repack_not_before: Mutex<Bounded<PathBuf, Instant>>,
    repacks: Semaphore,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            fresh: Cache::new(CACHE_CAPACITY),
            failures: Mutex::new(Bounded::new(CACHE_CAPACITY)),
            pending: Mutex::default(),
            processes: Semaphore::new(FETCH_PROCESSES),
            head_refreshed: Mutex::new(Bounded::new(CACHE_CAPACITY)),
            repack_not_before: Mutex::new(Bounded::new(CACHE_CAPACITY)),
            repacks: Semaphore::new(1),
        }
    }
}

fn cooldown(failures: u32) -> Duration {
    FAILURE_BASE_COOLDOWN
        .saturating_mul(2_u32.saturating_pow(failures.saturating_sub(1)))
        .min(FAILURE_MAX_COOLDOWN)
}

fn directory_error(cwd: &Path) -> GitCommandError {
    GitCommandError {
        operation: FETCH_OPERATION.to_owned(),
        command: "git fetch".to_owned(),
        cwd: cwd.to_string_lossy().into_owned(),
        detail: "Background Git fetch could not use its object directory.".to_owned(),
        ..GitCommandError::default()
    }
}

/// Settings that keep a repository's hooks from running.
#[derive(Default)]
struct NoHooks {
    configured: Vec<String>,
}

impl NoHooks {
    fn apply<'a>(&self, mut call: Call<'a>) -> Call<'a> {
        call.prefix = vec!["-c".into(), "core.hooksPath=/dev/null".into()];
        for name in &self.configured {
            call = call.config(format!("hook.{name}.enabled"), "false");
        }
        call
    }
}

/// The names of the `hook.<name>` sections in `config --null --get-regexp` output, or `None`
/// for a key that is not a hook's.
fn configured_hooks(output: &str) -> Option<Vec<String>> {
    let mut sections: Vec<(&str, bool)> = Vec::new();
    for record in output.split('\0').filter(|record| !record.is_empty()) {
        let (key, value) = match record.split_once('\n') {
            Some((key, value)) => (key, Some(value)),
            None => (record, None),
        };
        let (name, variable) = key.strip_prefix("hook.")?.rsplit_once('.')?;
        if name.is_empty() || !matches!(variable, "command" | "event" | "enabled") {
            return None;
        }
        // `hook.<event>.enabled` alone is Git 2.55's switch for an event, not a hook.
        let defines = match variable {
            "command" => value.is_some_and(|v| !v.is_empty()),
            "event" => value != Some(""),
            _ => false,
        };
        match sections.iter_mut().find(|(known, _)| *known == name) {
            Some(section) => section.1 |= defines,
            None => sections.push((name, defines)),
        }
    }
    Some(
        sections
            .into_iter()
            .filter(|(_, defines)| *defines)
            .map(|(name, _)| name.to_owned())
            .collect(),
    )
}

/// Git prints an entry C-quoted when it needs quoting; quote the rest the same way, so a path
/// holding the list separator stays one entry.
fn private_object_env(private: &Path, repository: &Path, count_objects: &str) -> Env {
    let quoted = |entry: &str| {
        if entry.starts_with('"') {
            entry.to_owned()
        } else {
            format!("\"{}\"", entry.replace('\\', "\\\\").replace('"', "\\\""))
        }
    };
    let repository = repository.to_string_lossy();
    let alternates: Vec<String> = std::iter::once(repository.as_ref())
        .chain(
            count_objects
                .split('\n')
                .filter_map(|line| line.strip_prefix("alternate: ")),
        )
        .map(quoted)
        .collect();
    vec![
        ("GIT_OBJECT_DIRECTORY".into(), Some(private.into())),
        (
            "GIT_ALTERNATE_OBJECT_DIRECTORIES".into(),
            Some(
                alternates
                    .join(if cfg!(windows) { ";" } else { ":" })
                    .into(),
            ),
        ),
    ]
}

/// Moves finished packs and loose objects into the repository, as Git's own quarantine does.
fn adopt_objects(private: &Path, repository: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(private)? {
        let entry = entry?;
        let directory = entry.file_name();
        let Some(name) = directory.to_str() else {
            continue;
        };
        let fan_out =
            name.len() == 2 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if name != "pack" && !fan_out {
            continue;
        }
        let mut names = std::fs::read_dir(entry.path())?
            .map(|file| file.map(|file| file.file_name()))
            .collect::<std::io::Result<Vec<_>>>()?;
        names.retain(|name| !name.to_string_lossy().starts_with("tmp_"));
        // A pack's index goes last: Git reads a pack as soon as it sees the index.
        names.sort_by_key(|name| name.to_string_lossy().ends_with(".idx"));
        if names.is_empty() {
            continue;
        }
        let target_directory = repository.join(&directory);
        std::fs::create_dir_all(&target_directory)?;
        for file in names {
            let target = target_directory.join(&file);
            if target.try_exists()? {
                continue;
            }
            std::fs::rename(entry.path().join(&file), target)?;
        }
    }
    Ok(())
}

/// Quoted for the hook's shell. Git for Windows starts hooks with its own sh, which reads
/// forward slashes.
fn shell_quoted(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    };
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Adopts the download once Git has locked the refs and before it moves them, so no ref points
/// at an object the repository lacks.
fn hook_script(private: &Path, objects: &Path, refs_moved: &Path) -> String {
    let target = shell_quoted(objects);
    [
        "#!/bin/sh".to_owned(),
        "test \"$1\" = prepared || exit 0".to_owned(),
        "read -r _ || exit 0".to_owned(),
        "cat >/dev/null".to_owned(),
        format!(": > {} || exit 1", shell_quoted(refs_moved)),
        format!("cd {} || exit 1", shell_quoted(private)),
        // A pack's index goes last. A link or copy, not a rename: Git for Windows may still hold
        // the file open.
        "for f in pack/pack-*.pack pack/pack-*.rev pack/pack-*.promisor [0-9a-f][0-9a-f]/* pack/pack-*.idx; do".to_owned(),
        "  test -f \"$f\" || continue".to_owned(),
        format!("  test -e {target}/\"$f\" && continue"),
        format!("  t={target}/\"${{f%/*}}/tmp_t3code_${{f##*/}}\""),
        format!("  mkdir -p {target}/\"${{f%/*}}\" || exit 1"),
        format!("  ln \"$f\" {target}/\"$f\" 2>/dev/null || {{ cp \"$f\" \"$t\" && mv \"$t\" {target}/\"$f\"; }} || exit 1"),
        "done".to_owned(),
        String::new(),
    ]
    .join("\n")
}

fn write_hook(path: &Path, script: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir(parent)?;
    }
    std::fs::write(path, script)?;
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    Ok(())
}

/// Git skips a hook it may not execute (a noexec mount) and moves the refs all the same, so the
/// hook has to be seen to start first. Windows has no such permission.
async fn hook_starts(hook: &Path, cwd: &Path) -> bool {
    if cfg!(windows) {
        return true;
    }
    let child = tokio::process::Command::new(hook)
        .current_dir(cwd)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(
        tokio::time::timeout(HOOK_START_TIMEOUT, child).await,
        Ok(Ok(status)) if status.success()
    )
}

impl Status {
    /// Fetches the upstream of the checked-out branch when the last fetch is old, waiting at most
    /// five seconds. Answers the upstream's remote name when it read one.
    pub(super) async fn refresh_upstream_if_stale(
        &self,
        cwd: &Path,
        known_head_ref: Option<&str>,
        await_fetch: bool,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        if (self.inner.fetch_interval)().is_zero() {
            return Ok(None);
        }
        let head_ref = match known_head_ref {
            Some(head_ref) => head_ref.to_owned(),
            None => {
                let output = Call::new(
                    "GitVcsDriver.refreshStatusUpstreamIfStale.headRef",
                    cwd,
                    ["symbolic-ref", "--quiet", "HEAD"],
                )
                .allow_failure()
                .stdout(self.git(), cancel)
                .await?;
                trim_ascii(&output).to_owned()
            }
        };
        if head_ref.is_empty() {
            return Ok(None);
        }
        let upstream = Call::new(
            "GitVcsDriver.refreshStatusUpstreamIfStale.upstreamRemote",
            cwd,
            ["for-each-ref", "--format=%(upstream:remotename)", &head_ref],
        )
        .allow_failure()
        .run(self.git(), cancel)
        .await?;
        if upstream.exit_code != 0 {
            return Ok(None);
        }
        let remote = trim_ascii(&upstream.stdout).to_owned();
        // Empty means no upstream; `.` means the upstream is a local branch.
        if remote.is_empty() || remote == "." {
            return Ok(Some(remote));
        }
        let key = (self.common_dir(cwd, cancel).await?, remote.clone());
        let lifetime = |fetched: &bool| {
            if *fetched {
                REFRESH_INTERVAL
            } else {
                let failures = lock(&self.inner.upstream.failures)
                    .get(&key)
                    .map_or(1, |(count, _)| *count);
                cooldown(failures)
            }
        };
        let fetch = async { Ok::<_, std::convert::Infallible>(self.fetch_upstream(&key).await) };
        let _ = self
            .inner
            .upstream
            .fresh
            .get_or_load(&key, lifetime, fetch)
            .await;
        if !await_fetch {
            return Ok(None);
        }
        // The cache answers after five seconds while the fetch keeps running.
        let pending = lock(&self.inner.upstream.pending).get(&key).cloned();
        if let Some(pending) = pending {
            let mut done = pending.done.subscribe();
            let _ = done.wait_for(Option::is_some).await;
        }
        Ok(Some(remote))
    }

    /// Lets a pull stand in for a status fetch of `remote` that has not started. One that is
    /// running is waited for instead, since it can still hold ref locks.
    ///
    /// # Errors
    /// If `cwd` is not in a repository.
    pub async fn claim_status_fetch(
        &self,
        cwd: &Path,
        remote: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<FetchClaim>, GitCommandError> {
        let key = (self.common_dir(cwd, cancel).await?, remote.to_owned());
        let Some(pending) = lock(&self.inner.upstream.pending).get(&key).cloned() else {
            return Ok(None);
        };
        {
            let mut phase = lock(&pending.phase);
            if *phase == Phase::Queued {
                *phase = Phase::Claimed;
                pending.claimed.cancel();
                drop(phase);
                return Ok(Some(FetchClaim { pending }));
            }
        }
        let mut done = pending.done.subscribe();
        tokio::select! {
            _ = done.wait_for(Option::is_some) => {}
            () = cancel.cancelled() => {}
        }
        Ok(None)
    }

    /// Whether the refs may be taken as current: false only when a fetch just failed.
    async fn fetch_upstream(&self, key: &Key) -> bool {
        let cooling = lock(&self.inner.upstream.failures)
            .get(key)
            .is_some_and(|(_, retry_at)| Instant::now() < *retry_at);
        if cooling {
            return true;
        }
        let pending = {
            let mut running = lock(&self.inner.upstream.pending);
            match running.get(key) {
                Some(pending) => Arc::clone(pending),
                None => {
                    let pending = Arc::new(Pending {
                        phase: Mutex::new(Phase::Queued),
                        claimed: CancellationToken::new(),
                        finished: watch::Sender::new(None),
                        done: watch::Sender::new(None),
                    });
                    running.insert(key.clone(), Arc::clone(&pending));
                    // Poll deadlines and disconnected clients must not interrupt a healthy
                    // writer, so the fetch runs apart from its callers.
                    tokio::spawn(
                        self.clone()
                            .run_fetch_task(key.clone(), Arc::clone(&pending)),
                    );
                    pending
                }
            }
        };
        let mut done = pending.done.subscribe();
        let Ok(Ok(outcome)) =
            tokio::time::timeout(REFRESH_TIMEOUT, done.wait_for(Option::is_some)).await
        else {
            tracing::debug!(
                "background Git fetch is still running; using the last fetched references"
            );
            return true;
        };
        let fetched = *outcome == Some(true);
        if fetched {
            self.schedule_repack(&key.0);
        }
        fetched
    }

    async fn run_fetch_task(self, key: Key, pending: Arc<Pending>) {
        let processes = &self.inner.upstream.processes;
        let shutdown = self.inner.shutdown.clone();
        let outcome = tokio::select! {
            permit = processes.acquire() => {
                let started = {
                    let mut phase = lock(&pending.phase);
                    let queued = *phase == Phase::Queued;
                    if queued {
                        *phase = Phase::Running;
                    }
                    queued
                };
                let outcome = if started {
                    Some(self.fetch_and_follow(&key).await)
                } else {
                    None
                };
                drop(permit);
                outcome
            }
            () = pending.claimed.cancelled() => None,
            () = shutdown.cancelled() => Some(false),
        };
        let fetched = match outcome {
            Some(fetched) => fetched,
            None => {
                let mut finished = pending.finished.subscribe();
                let claimed = tokio::select! {
                    value = finished.wait_for(Option::is_some) => value.is_ok_and(|v| *v == Some(true)),
                    () = shutdown.cancelled() => true,
                };
                if claimed {
                    true
                } else {
                    let permit = processes.acquire().await;
                    let fetched = self.fetch_and_follow(&key).await;
                    drop(permit);
                    fetched
                }
            }
        };
        let mut running = lock(&self.inner.upstream.pending);
        if running
            .get(&key)
            .is_some_and(|current| Arc::ptr_eq(current, &pending))
        {
            running.remove(&key);
        }
        drop(running);
        pending.done.send_replace(Some(fetched));
    }

    async fn fetch_and_follow(&self, key: &Key) -> bool {
        let (common_dir, remote) = key;
        match self.fetch_isolated(common_dir, remote).await {
            Ok(ssh) => {
                lock(&self.inner.upstream.failures).remove(key);
                let cancel = self.inner.shutdown.clone();
                self.follow_remote_head(common_dir, remote, Some(&ssh), &cancel)
                    .await;
                true
            }
            Err(error) => {
                let mut failures = lock(&self.inner.upstream.failures);
                let count = failures.get(key).map_or(0, |(count, _)| *count) + 1;
                failures.insert(key.clone(), (count, Instant::now() + cooldown(count)));
                drop(failures);
                tracing::warn!(%error, "background Git fetch failed");
                false
            }
        }
    }

    async fn read_hooks(&self, cwd: &Path) -> Result<NoHooks, GitCommandError> {
        let call = Call::new(
            "GitVcsDriver.configuredHooks",
            cwd,
            [
                "config",
                "--null",
                "--get-regexp",
                "^hook\\..+\\.(command|event|enabled)$",
            ],
        )
        // `git config` alone reads only the file `GIT_CONFIG` names.
        .env_remove("GIT_CONFIG")
        .allow_failure();
        let mut unreadable = call.error("Could not read the hooks in Git's configuration.");
        let listed = call.run(self.git(), &self.inner.shutdown).await?;
        // Git exits 1 when no key matches.
        if listed.exit_code == 1 && listed.stdout.is_empty() {
            return Ok(NoHooks::default());
        }
        let configured = (listed.exit_code == 0 && !listed.stdout_truncated)
            .then(|| configured_hooks(&listed.stdout))
            .flatten();
        match configured {
            Some(configured) => Ok(NoHooks { configured }),
            None => {
                unreadable.exit_code = Some(listed.exit_code);
                Err(unreadable)
            }
        }
    }

    /// SSH settings from the user's own config only, pinned in the environment so the fetch
    /// cannot pick up settings from the repository.
    async fn ssh_env(
        &self,
        cwd: &Path,
        common_dir: &Path,
        hooks: &NoHooks,
    ) -> Result<Env, GitCommandError> {
        let mut args = git_dir_args(common_dir);
        args.extend(
            [
                "config",
                "--includes",
                "--null",
                "--show-scope",
                "--get-regexp",
                "^(core\\.sshcommand|ssh\\.variant)$",
            ]
            .map(str::to_owned),
        );
        let mut call = Call::new("GitVcsDriver.statusFetchSshEnv", cwd, &args).allow_failure();
        for key in environment_keys("GIT_CONFIG") {
            call = call.env_remove(key);
        }
        let call = hooks.apply(call);
        let mut unreadable = call.error("Could not read SSH settings for background Git fetch.");
        let listed = call.run(self.git(), &self.inner.shutdown).await?;
        unreadable.exit_code = Some(listed.exit_code);
        let mut command: Option<Option<String>> = None;
        let mut variant: Option<Option<String>> = None;
        // Git exits 1 when neither key matches, even if tracing wrote to stderr.
        if listed.exit_code != 1 || !listed.stdout.is_empty() {
            let records = listed
                .stdout
                .strip_suffix('\0')
                .filter(|_| listed.exit_code == 0 && !listed.stdout_truncated);
            let Some(records) = records else {
                return Err(unreadable);
            };
            let records: Vec<&str> = records.split('\0').collect();
            let (pairs, rest) = records.as_chunks::<2>();
            if !rest.is_empty() {
                return Err(unreadable);
            }
            for pair in pairs {
                if !matches!(pair[0], "system" | "global" | "command") {
                    continue;
                }
                let (key, value) = match pair[1].split_once('\n') {
                    Some((key, value)) => (key, Some(value.to_owned())),
                    None => (pair[1], None),
                };
                match key {
                    "core.sshcommand" => command = Some(value),
                    "ssh.variant" => variant = Some(value),
                    _ => {}
                }
            }
        }
        let inherited = |name: &str| {
            self.git()
                .environment(&[], name)
                .map(|value| value.to_string_lossy().into_owned())
        };
        let command = inherited("GIT_SSH_COMMAND").map(Some).or(command);
        let variant = inherited("GIT_SSH_VARIANT").map(Some).or(variant);
        if command == Some(None) || variant == Some(None) {
            return Err(unreadable);
        }
        // Legacy GIT_SSH is an executable path; GIT_SSH_COMMAND is shell syntax.
        let executable = inherited("GIT_SSH")
            .map(|path| {
                if cfg!(windows) {
                    path.replace('\\', "/")
                } else {
                    path
                }
            })
            .unwrap_or_else(|| "ssh".to_owned());
        let plain = !executable.is_empty()
            && executable
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_./:+-".contains(c));
        let fallback = if plain {
            executable
        } else {
            format!("'{}'", executable.replace('\'', "'\\''"))
        };
        let mut env = Env::new();
        for (name, value) in [
            ("GIT_SSH_COMMAND", command.flatten().unwrap_or(fallback)),
            (
                "GIT_SSH_VARIANT",
                variant.flatten().unwrap_or_else(|| "auto".to_owned()),
            ),
        ] {
            for key in environment_keys(name) {
                env.push((key, Some(value.clone().into())));
            }
        }
        Ok(env)
    }

    /// The environment of a network command nobody is there to answer a prompt for.
    fn silent_env(&self) -> Env {
        let preserve = self
            .git()
            .environment(&[], "T3CODE_GIT_PRESERVE_ASKPASS")
            .is_some_and(|value| value == "1");
        let askpass = preserve
            .then(|| self.git().environment(&[], "GIT_ASKPASS"))
            .flatten()
            .unwrap_or_default();
        vec![
            ("GCM_INTERACTIVE".into(), Some("never".into())),
            ("GIT_ASKPASS".into(), Some(askpass)),
            ("GIT_TERMINAL_PROMPT".into(), Some("0".into())),
            ("SSH_ASKPASS".into(), Some("".into())),
            ("SSH_ASKPASS_REQUIRE".into(), Some("never".into())),
        ]
    }

    async fn adopt(&self, private: &Path, objects: &Path) -> std::io::Result<()> {
        let (private, objects) = (private.to_path_buf(), objects.to_path_buf());
        tokio::task::spawn_blocking(move || adopt_objects(&private, &objects))
            .await
            .map_err(std::io::Error::other)?
    }

    /// Fetches into a directory only this fetch writes to, named like Git's own quarantine so
    /// `git gc` prunes one a crash left. A killed fetch so leaves no `tmp_pack_*` behind.
    async fn fetch_isolated(
        &self,
        common_dir: &Path,
        remote: &str,
    ) -> Result<Env, GitCommandError> {
        let cwd = checkout_of(common_dir);
        let objects = common_dir.join("objects");
        let private = tempfile::Builder::new()
            .prefix("tmp_objdir-t3code-")
            .tempdir_in(&objects)
            .map_err(|_| directory_error(cwd))?;
        let result = self
            .fetch_into(common_dir, remote, &objects, private.path())
            .await;
        if let Err(error) = private.close() {
            tracing::warn!(%error, "could not remove a background Git fetch's object directory");
        }
        result
    }

    async fn fetch_into(
        &self,
        common_dir: &Path,
        remote: &str,
        objects: &Path,
        private: &Path,
    ) -> Result<Env, GitCommandError> {
        let cwd = checkout_of(common_dir);
        let cancel = &self.inner.shutdown;
        let hooks = self.read_hooks(cwd).await?;
        let ssh = self.ssh_env(cwd, common_dir, &hooks).await?;
        // Only this file can start an alternates chain, and Git must resolve it again if a
        // nested alternate changes.
        let has_alternates = objects
            .join("info")
            .join("alternates")
            .try_exists()
            .unwrap_or(true);
        let mut alternates = String::new();
        if has_alternates {
            let mut args = git_dir_args(common_dir);
            args.extend(["count-objects", "-v"].map(str::to_owned));
            let call = Call::new("GitVcsDriver.fetchRemoteForStatus.alternates", cwd, &args);
            alternates = hooks.apply(call).stdout(self.git(), cancel).await?;
        }
        let mut environment = self.silent_env();
        environment.extend(ssh.iter().cloned());

        let fetch = |operation: &'static str, mode: &str, extra: &[String], writable: &Path| {
            let mut args = extra.to_vec();
            args.extend(git_dir_args(common_dir));
            // FETCH_HEAD is written without a lock; overlapping a user's `git pull` makes that
            // pull fail.
            args.extend(
                [
                    "fetch",
                    mode,
                    "--no-tags",
                    "--no-write-fetch-head",
                    "--",
                    remote,
                ]
                .map(str::to_owned),
            );
            let mut call = Call::new(operation, cwd, &args)
                .timeout(FETCH_TIMEOUT)
                .envs(&environment)
                .envs(&private_object_env(writable, objects, &alternates));
            call.failure_detail = Some("Background Git fetch exited with a non-zero status.");
            hooks.apply(call)
        };
        // A repository's refs may have moved even when the fetch failed.
        let invalidate = || {
            self.inner.refs.bump(common_dir);
        };

        let hooks_directory = private.join("hooks");
        let hook = hooks_directory.join("reference-transaction");
        // Each invalidation republishes status, so a fetch that moved nothing must not cause one.
        let refs_moved = hooks_directory.join("refs-moved");
        let hook_ready = self.git_at_least(cwd, 28, cancel).await && {
            write_hook(&hook, &hook_script(private, objects, &refs_moved))
                .map_err(|_| directory_error(cwd))?;
            hook_starts(&hook, private).await
        };
        if hook_ready {
            let mut setting = OsString::from("core.hooksPath=");
            setting.push(&hooks_directory);
            let extra = ["-c".to_owned(), setting.to_string_lossy().into_owned()];
            let result = fetch(FETCH_OPERATION, "--quiet", &extra, private)
                .run(self.git(), cancel)
                .await;
            // Keeps what a failed fetch finished downloading, so the next poll need not again.
            if let Err(error) = self.adopt(private, objects).await {
                tracing::warn!(%error, "could not adopt a background Git fetch's objects");
            }
            if result.is_err() || refs_moved.try_exists().unwrap_or(true) {
                invalidate();
            }
            result?;
            return Ok(ssh);
        }
        let dry = fetch(
            "GitVcsDriver.fetchRemoteForStatus.download",
            "--dry-run",
            &[],
            private,
        )
        .run(self.git(), cancel)
        .await?;
        self.adopt(private, objects)
            .await
            .map_err(|_| directory_error(cwd))?;
        // A dry run names each ref it would move on stderr and is silent when none would.
        if dry.stderr.trim().is_empty() {
            return Ok(ssh);
        }
        // This fetch may only move refs to objects the repository now holds. If the remote moved
        // on, it gets an object directory where `pack` is a file and every transfer is a pack: it
        // then fails, moves nothing, and the next poll downloads.
        let sealed = private.join("sealed");
        std::fs::create_dir(&sealed)
            .and_then(|()| std::fs::write(sealed.join("pack"), ""))
            .map_err(|_| directory_error(cwd))?;
        let extra = ["-c".to_owned(), "fetch.unpackLimit=1".to_owned()];
        let result = fetch(FETCH_OPERATION, "--quiet", &extra, &sealed)
            .run(self.git(), cancel)
            .await;
        invalidate();
        result?;
        Ok(ssh)
    }

    /// Fetch never moves an existing `<remote>/HEAD`, so a remote that changed its default branch
    /// keeps the old one here. Only the background poll is throttled; after an explicit fetch,
    /// which passes no `ssh` environment, the remote is always asked.
    async fn follow_remote_head(
        &self,
        common_dir: &Path,
        remote: &str,
        ssh: Option<&Env>,
        cancel: &CancellationToken,
    ) {
        let key = (common_dir.to_path_buf(), remote.to_owned());
        {
            let mut refreshed = lock(&self.inner.upstream.head_refreshed);
            if ssh.is_some()
                && refreshed
                    .get(&key)
                    .is_some_and(|at| at.elapsed() < REMOTE_HEAD_INTERVAL)
            {
                return;
            }
            refreshed.insert(key, Instant::now());
        }
        if let Err(error) = self.read_remote_head(common_dir, remote, ssh, cancel).await {
            tracing::debug!(%error, "could not follow the remote's default branch");
        }
    }

    /// The explicit fetch's version of following a remote's default branch.
    pub async fn refresh_remote_head(
        &self,
        common_dir: &Path,
        remote: &str,
        cancel: &CancellationToken,
    ) {
        self.follow_remote_head(common_dir, remote, None, cancel)
            .await;
    }

    async fn read_remote_head(
        &self,
        common_dir: &Path,
        remote: &str,
        ssh: Option<&Env>,
        cancel: &CancellationToken,
    ) -> Result<(), GitCommandError> {
        const OPERATION: &str = "GitVcsDriver.refreshRemoteHead";
        let cwd = checkout_of(common_dir);
        let git_dir = git_dir_args(common_dir);
        let call = |args: &[&str]| {
            let args = git_dir
                .iter()
                .map(String::as_str)
                .chain(args.iter().copied());
            Call::new(OPERATION, cwd, args).allow_failure()
        };
        let network = |args: &[&str]| {
            let mut call = call(args).envs(&self.silent_env()).timeout(REFRESH_TIMEOUT);
            if let Some(ssh) = ssh {
                call = call.envs(ssh);
            }
            call
        };
        // Git's own opt-outs from moving `<remote>/HEAD` on fetch.
        let follow_key = format!("remote.{remote}.followRemoteHEAD");
        let follow = call(&["config", "--get", &follow_key])
            .stdout(self.git(), cancel)
            .await?;
        let follow = trim_ascii(&follow);
        if follow == "never" || follow == "warn" || follow.starts_with("warn-if-not-") {
            return Ok(());
        }
        let before = self
            .resolve_default_branch(cwd, remote, &git_dir, cancel)
            .await?;
        // `set-head --auto` rewrites `<remote>/HEAD` and appends to its reflog even when nothing
        // changed, so ask first.
        let listed = network(&["ls-remote", "--symref", "--", remote, "HEAD"])
            .run(self.git(), cancel)
            .await?;
        if listed.exit_code != 0 {
            return Ok(());
        }
        let lines = || listed.stdout.split('\n');
        let remote_default = lines().find_map(|line| {
            line.strip_prefix("ref: refs/heads/")?
                .strip_suffix("\tHEAD")
                .filter(|name| !name.is_empty())
        });
        if remote_default.is_some() && remote_default == before.as_deref() {
            return Ok(());
        }
        if let Some(name) = remote_default {
            // Fails without writing when the new default has not been fetched yet.
            call(&["remote", "set-head", "--", remote, name])
                .run(self.git(), cancel)
                .await?;
        } else {
            // Without a symref, `set-head --auto` guesses from object ids. Skip it while the
            // current default still points where the remote's HEAD does.
            let Some(head) = lines().find_map(|line| {
                line.strip_suffix("\tHEAD").filter(|oid| {
                    !oid.is_empty() && oid.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                })
            }) else {
                return Ok(());
            };
            if before.is_some() {
                let reference = format!("refs/remotes/{remote}/HEAD");
                let local = call(&["rev-parse", "--verify", "--quiet", &reference])
                    .run(self.git(), cancel)
                    .await?;
                if local.exit_code == 0 && trim_ascii(&local.stdout) == head {
                    return Ok(());
                }
            }
            network(&["remote", "set-head", "--auto", "--", remote])
                .run(self.git(), cancel)
                .await?;
        }
        let after = self
            .resolve_default_branch(cwd, remote, &git_dir, cancel)
            .await?;
        if after != before {
            self.inner.refs.bump(common_dir);
            self.inner
                .default_branches
                .invalidate(&common_dir.to_path_buf());
        }
        Ok(())
    }

    fn defer_repack(&self, common_dir: &Path, delay: Duration) {
        lock(&self.inner.upstream.repack_not_before)
            .insert(common_dir.to_path_buf(), Instant::now() + delay);
    }

    /// Runs apart from the status that schedules it, which only needs the fetched refs.
    fn schedule_repack(&self, common_dir: &Path) {
        let not_before = lock(&self.inner.upstream.repack_not_before)
            .get(common_dir)
            .copied();
        if not_before.is_some_and(|at| Instant::now() < at) {
            return;
        }
        self.defer_repack(common_dir, REPACK_INTERVAL);
        let status = self.clone();
        let common_dir = common_dir.to_path_buf();
        tokio::spawn(async move {
            let permit = status.inner.upstream.repacks.acquire().await;
            // A repack that fails would fail again on every poll and can leave its unfinished
            // pack behind each time, so it waits a day.
            if let Err(error) = status.repack_fetched_objects(&common_dir).await {
                status.defer_repack(&common_dir, REPACK_FAILURE_COOLDOWN);
                tracing::warn!(%error, "could not repack a background Git fetch's objects");
            }
            drop(permit);
        });
    }

    /// The server's git never starts auto maintenance, so nothing else packs what background
    /// fetches add. A geometric repack leaves a large pack alone.
    async fn repack_fetched_objects(
        &self,
        common_dir: &Path,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let cwd = checkout_of(common_dir);
        let cancel = &self.inner.shutdown;
        // Repack corrupted repositories before Git 2.37 and broke on alternates before 2.41.
        if !self.git_at_least(cwd, 41, cancel).await {
            return Ok(());
        }
        let git_dir = git_dir_args(common_dir);
        let command = |operation: &'static str, args: &[&str]| {
            let args = git_dir
                .iter()
                .map(String::as_str)
                .chain(args.iter().copied());
            Call::new(operation, cwd, args)
        };
        // Before 2.53 it fails in a partial clone.
        if !self.git_at_least(cwd, 53, cancel).await {
            let mut call = command(
                "GitVcsDriver.repackFetchedObjects.config",
                &[
                    "config",
                    "--type=bool-or-str",
                    "--get-regexp",
                    "^(extensions\\.partialclone|remote\\..+\\.(promisor|partialclonefilter)|core\\.multipackindex)$",
                ],
            )
            .allow_failure();
            for key in environment_keys("GIT_CONFIG") {
                call = call.env_remove(key);
            }
            let config = call.stdout(self.git(), cancel).await?;
            if config.lines().any(is_partial_clone_setting) {
                return self.index_fetched_packs(common_dir, &config).await;
            }
        }
        let counts = command(
            "GitVcsDriver.repackFetchedObjects.count",
            &["count-objects", "-v"],
        )
        .stdout(self.git(), cancel)
        .await?;
        let count = |name: &str| {
            counts
                .lines()
                .find_map(|line| line.strip_prefix(name)?.parse::<u64>().ok())
                .unwrap_or(0)
        };
        if count("packs: ") <= PACK_LIMIT && count("count: ") <= LOOSE_LIMIT {
            return Ok(());
        }
        command(
            "GitVcsDriver.repackFetchedObjects",
            &["repack", "-d", "-l", "-q", "--geometric=2"],
        )
        .timeout(REPACK_TIMEOUT)
        .run(self.git(), cancel)
        .await?;
        Ok(())
    }

    /// In a partial clone, one index over the fetched packs instead of a repack.
    async fn index_fetched_packs(
        &self,
        common_dir: &Path,
        config: &str,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let disabled = config
            .lines()
            .filter_map(|line| line.strip_prefix("core.multipackindex "))
            .next_back()
            == Some("false");
        if disabled {
            return Ok(());
        }
        let pack_directory = common_dir.join("objects").join("pack");
        let names = std::fs::read_dir(&pack_directory)?
            .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
            .collect::<std::io::Result<Vec<_>>>()?;
        let packs = names
            .iter()
            .filter(|name| name.starts_with("pack-") && name.ends_with(".pack"))
            .count() as u64;
        let bitmap = names
            .iter()
            .any(|name| name.starts_with("multi-pack-index-") && name.ends_with(".bitmap"));
        if packs <= PACK_LIMIT || bitmap {
            return Ok(());
        }
        let indexed = indexed_packs(&pack_directory.join("multi-pack-index")).unwrap_or(0);
        if packs.saturating_sub(indexed) <= PACK_LIMIT {
            return Ok(());
        }
        // Git leaves the directory behind when it converts a chain to a single index.
        let chain = pack_directory
            .join("multi-pack-index.d")
            .join("multi-pack-index-chain");
        if chain.try_exists()? {
            return Ok(());
        }
        // A running repack names its packs ".tmp-*" and renames or deletes them when it ends.
        let input: String = names
            .iter()
            .filter(|name| name.ends_with(".idx") && !name.starts_with(".tmp-"))
            .map(|name| format!("{name}\n"))
            .collect();
        let mut args = git_dir_args(common_dir);
        args.extend(["multi-pack-index", "write", "--stdin-packs"].map(str::to_owned));
        Call::new(
            "GitVcsDriver.indexFetchedPacks",
            checkout_of(common_dir),
            &args,
        )
        .stdin(input)
        .timeout(REPACK_TIMEOUT)
        .run(self.git(), &self.inner.shutdown)
        .await?;
        Ok(())
    }
}

fn is_partial_clone_setting(line: &str) -> bool {
    let after_name = |prefix: &str| {
        line.strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty())
    };
    after_name("extensions.partialclone ")
        || line.strip_prefix("remote.").is_some_and(|rest| {
            rest.ends_with(".promisor true") || rest.contains(".partialclonefilter ")
        })
}

/// The header is "MIDX", four one-byte fields, then the big-endian count of packs it lists.
fn indexed_packs(path: &Path) -> Option<u64> {
    let mut header = [0_u8; 12];
    std::io::Read::read_exact(&mut std::fs::File::open(path).ok()?, &mut header).ok()?;
    if header[..4] != *b"MIDX" {
        return Some(0);
    }
    let count = <[u8; 4]>::try_from(&header[8..12]).ok()?;
    Some(u32::from_be_bytes(count).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sections_that_define_a_hook_are_disabled() {
        let output =
            "hook.lint.command\nrun\0hook.lint.event\npre-push\0hook.pre-push.enabled\nfalse\0";
        assert_eq!(configured_hooks(output), Some(vec!["lint".to_owned()]));
        assert_eq!(configured_hooks("core.editor\nvi\0"), None);
    }
}
