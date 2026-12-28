//! Compare the chosen homes on request. Only an explicit rescue downloads objects.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use crate::driver::Cmd;
use crate::homes::{self, Homes};
use crate::status::exec::Call;
use crate::{DriverError, Git, GitCommandError, GitDriver, HookPolicy};

const COMPARE: &str = "GitVcsDriver.compareMirror";
const RESCUE: &str = "GitVcsDriver.rescueMirrorBranch";
const CHOICE_CHANGED: &str = "The selected primary or mirror changed. Refresh the Git panel.";
const HISTORY_LIMIT: usize = 32;
const HISTORY_TIME: Duration = Duration::from_secs(3);
const QUIET: [(&str, &str); 7] = [
    ("GCM_INTERACTIVE", "never"),
    ("GIT_ASKPASS", ""),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("SSH_ASKPASS", ""),
    ("SSH_ASKPASS_REQUIRE", "never"),
    ("GIT_LFS_SKIP_SMUDGE", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
];

/// Ordered by what the user needs to see first. A known risk of losing a branch wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    InSync,
    Behind,
    Unknown,
    Own,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    pub state: State,
    /// Only differences, including tips whose relationship this clone cannot prove.
    pub branches: Vec<Branch>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub state: State,
    pub primary_oid: Option<String>,
    pub mirror_oid: Option<String>,
}

impl Comparison {
    fn unknown(reason: impl Into<String>) -> Self {
        Self {
            state: State::Unknown,
            branches: Vec::new(),
            reason: Some(reason.into()),
        }
    }
}

type Heads = BTreeMap<String, String>;

fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64)
        && oid.bytes().all(|b| b.is_ascii_hexdigit())
        && oid.bytes().any(|b| b != b'0')
}

async fn heads(
    git: &Git,
    cwd: &Path,
    remote: &str,
    branch: Option<&str>,
    cancel: &CancellationToken,
) -> Result<Heads, String> {
    let mut call = Call::new(
        COMPARE,
        cwd,
        ["ls-remote", "--refs", "--heads", "--", remote],
    )
    .config("http.followRedirects", "false")
    .timeout(Duration::from_secs(15))
    .allow_failure();
    if let Some(name) = branch {
        call.args.push(format!("refs/heads/{name}").into());
    }
    for (name, value) in QUIET {
        call = call.env(name, value);
    }
    let output = call.run(git, cancel).await.map_err(|error| error.detail)?;
    if output.exit_code != 0 {
        return Err(crate::sync::fetch_failure_detail(&output.stderr)
            .unwrap_or("Git could not list the remote branches.")
            .to_owned());
    }
    const INVALID: &str = "Git returned an invalid or incomplete list of branches.";
    if output.stdout_invalid_utf8 || output.stdout_truncated {
        return Err(INVALID.to_owned());
    }
    let mut heads = Heads::new();
    for row in output.stdout.lines() {
        let (oid, name) = row.split_once("\trefs/heads/").ok_or(INVALID)?;
        if !valid_oid(oid)
            || name.is_empty()
            || name.chars().any(char::is_control)
            || heads.insert(name.to_owned(), oid.to_owned()).is_some()
        {
            return Err(INVALID.to_owned());
        }
    }
    Ok(heads)
}

fn local_call<'a>(cwd: &'a Path, args: &[&str]) -> Call<'a> {
    // Older Git versions can ignore GIT_NO_LAZY_FETCH. Block all transports as well.
    Call::new(COMPARE, cwd, args)
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
}

/// Reuse proofs when several branches point at the same two commits. Bound both
/// the walk and the number of processes even if the remote advertises many refs.
struct History<'a> {
    pairs: HashMap<(&'a str, &'a str), State>,
    deadline: Instant,
    complete: Option<bool>,
}

impl<'a> History<'a> {
    async fn compare(
        &mut self,
        git: &Git,
        cwd: &Path,
        primary: &'a str,
        mirror: &'a str,
        cancel: &CancellationToken,
    ) -> State {
        if let Some(&state) = self.pairs.get(&(primary, mirror)) {
            return state;
        }
        let Some(left) = self.deadline.checked_duration_since(Instant::now()) else {
            return State::Unknown;
        };
        if self.pairs.len() >= HISTORY_LIMIT || cancel.is_cancelled() {
            return State::Unknown;
        }
        let result = local_call(cwd, &["merge-base", primary, mirror])
            .timeout(left)
            .allow_failure()
            .run(git, cancel)
            .await;
        let state = match result {
            Ok(out) if out.exit_code == 0 && out.stdout.trim() == mirror => State::Behind,
            Ok(out) if out.exit_code == 0 && out.stdout.trim() == primary => State::Own,
            // A shallow boundary can hide an ancestor, even when Git found a common base.
            Ok(out)
                if out.stderr.is_empty()
                    && ((out.exit_code == 0 && valid_oid(out.stdout.trim()))
                        || (out.exit_code == 1 && out.stdout.is_empty())) =>
            {
                if self.complete.is_none() {
                    let left = self.deadline.saturating_duration_since(Instant::now());
                    self.complete = Some(
                        local_call(cwd, &["rev-parse", "--is-shallow-repository"])
                            .timeout(left)
                            .stdout(git, cancel)
                            .await
                            .is_ok_and(|text| text.trim() == "false"),
                    );
                }
                if self.complete == Some(true) {
                    State::Own
                } else {
                    State::Unknown
                }
            }
            _ => State::Unknown,
        };
        self.pairs.insert((primary, mirror), state);
        state
    }
}

/// Read both sets of advertised tips without fetching or updating tracking refs.
/// Returns `None` if no mirror was selected.
pub async fn compare(
    git: &Git,
    cwd: &Path,
    homes: &Homes,
    cancel: &CancellationToken,
) -> Option<Comparison> {
    let mirror = homes.mirror.as_deref()?;
    let Some(primary) = homes.primary_name() else {
        return Some(Comparison::unknown(CHOICE_CHANGED));
    };
    // A cached panel can outlive the selection. Never hand a stale name to
    // ls-remote, which also accepts a filesystem path or URL in its place.
    let current = match homes::read(git, cwd, cancel).await {
        Ok(current) => current,
        Err(error) => return Some(Comparison::unknown(error.detail)),
    };
    if current.primary_name() != Some(primary)
        || current.mirror.as_deref() != Some(mirror)
        || current.remote(primary) != homes.remote(primary)
        || current.remote(mirror) != homes.remote(mirror)
    {
        return Some(Comparison::unknown(CHOICE_CHANGED));
    }
    let (left, right) = tokio::join!(
        heads(git, cwd, primary, None, cancel),
        heads(git, cwd, mirror, None, cancel),
    );
    let (primary, mirror) = match (left, right) {
        (Ok(left), Ok(right)) => (left, right),
        (Err(reason), _) => {
            return Some(Comparison::unknown(format!(
                "The primary did not answer. {reason}"
            )));
        }
        (_, Err(reason)) => {
            return Some(Comparison::unknown(format!(
                "The mirror did not answer. {reason}"
            )));
        }
    };
    let mut history = History {
        pairs: HashMap::new(),
        deadline: Instant::now() + HISTORY_TIME,
        complete: None,
    };
    let mut comparison = Comparison {
        state: State::InSync,
        branches: Vec::new(),
        reason: None,
    };
    for name in primary.keys().chain(mirror.keys()).collect::<BTreeSet<_>>() {
        let (left, right) = (primary.get(name), mirror.get(name));
        let state = match (left, right) {
            (Some(a), Some(b)) if a != b => history.compare(git, cwd, a, b, cancel).await,
            (Some(_), None) => State::Behind,
            (None, Some(_)) => State::Own,
            _ => continue,
        };
        if state == State::Unknown && comparison.reason.is_none() {
            comparison.reason = Some("This clone could not confirm the history of every branch. You can save the mirror tips locally.".to_owned());
        }
        comparison.state = comparison.state.max(state);
        comparison.branches.push(Branch {
            name: name.clone(),
            state,
            primary_oid: left.cloned(),
            mirror_oid: right.cloned(),
        });
    }
    Some(comparison)
}

async fn check_destination(
    git: &Git,
    cwd: &Path,
    local: &str,
    cancel: &CancellationToken,
) -> Result<(), DriverError> {
    let invalid = || GitCommandError::new(RESCUE, cwd, "Choose a new, valid local branch name.");
    if local.is_empty()
        || local.starts_with("refs/")
        || local.contains("@{")
        || local.chars().any(char::is_control)
        || !local_call(cwd, &["check-ref-format", "--branch", local])
            .stdout(git, cancel)
            .await
            .is_ok_and(|name| name.trim_end() == local)
    {
        return Err(invalid().into());
    }
    let target = format!("refs/heads/{local}");
    let exists = local_call(cwd, &["show-ref", "--verify", "--quiet", &target])
        .allow_failure()
        .run(git, cancel)
        .await?;
    // A worktree may already be on an unborn branch with no ref yet.
    let trees = local_call(cwd, &["worktree", "list", "--porcelain", "-z"])
        .stdout(git, cancel)
        .await?;
    if exists.exit_code != 1
        || trees
            .split('\0')
            .any(|line| line.strip_prefix("branch ") == Some(target.as_str()))
    {
        return Err(invalid().into());
    }
    Ok(())
}

/// Preserve the displayed mirror tip in a new local branch without changing the checkout.
///
/// # Errors
/// If the selection or tip changed, the destination is taken, or Git cannot fetch or save it.
pub async fn rescue(
    driver: &GitDriver,
    cwd: &Path,
    mirror: &str,
    branch: &str,
    oid: &str,
    local: &str,
    cancel: &CancellationToken,
) -> Result<(), DriverError> {
    let failed = |message: &str| GitCommandError::new(RESCUE, cwd, message);
    if !valid_oid(oid)
        || branch.is_empty()
        || branch.chars().any(char::is_control)
        || branch.contains(['*', '?', '[', '\\', ':'])
    {
        return Err(failed("Choose a branch from the current mirror comparison.").into());
    }
    let driver = driver.with_hooks(HookPolicy::None);
    let _guard = driver.lock_shared_config(cwd, cancel).await?;
    let git = driver.git();
    let homes = homes::read(git, cwd, cancel).await?;
    if homes.primary_name().is_none() || homes.mirror.as_deref() != Some(mirror) {
        return Err(failed(CHOICE_CHANGED).into());
    }
    check_destination(git, cwd, local, cancel).await?;
    // Git can consult a configured bundle server before the selected remote.
    let bundle = local_call(cwd, &["config", "--get", "fetch.bundleURI"])
        .env_remove("GIT_CONFIG")
        .allow_failure()
        .run(git, cancel)
        .await?;
    if bundle.exit_code != 1 {
        return Err(failed(
            "Cannot safely limit this fetch to the mirror. Check Git's fetch.bundleURI setting.",
        )
        .into());
    }
    let advertised = heads(git, cwd, mirror, Some(branch), cancel)
        .await
        .map_err(|detail| failed(&detail))?;
    if advertised.get(branch).map(String::as_str) != Some(oid) {
        return Err(failed(
            "The mirror branch changed. Refresh the Git panel and choose it again.",
        )
        .into());
    }

    // Ask for exactly the selected object. An empty refmap suppresses even an
    // explicitly configured mapping into the user's local or tracking branches.
    let mut fetch = Cmd::new(
        RESCUE,
        cwd,
        [
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-prune",
            "--no-prune-tags",
            "--no-recurse-submodules",
            "--no-auto-maintenance",
            "--no-write-commit-graph",
            "--no-write-fetch-head",
            "--refmap=",
            "--",
            mirror,
            oid,
        ],
    )
    .config("http.followRedirects", "false")
    .config("fetch.followRemoteHEAD", "never")
    .config(format!("remote.{mirror}.followRemoteHEAD"), "never")
    .timeout(Duration::from_mins(5))
    .fallback("Git could not fetch the selected mirror commit.");
    for (name, value) in QUIET {
        fetch = fetch.env(name, value);
    }
    driver.exec(fetch, cancel).await?;
    // Another writer may have created the branch during the fetch. Only Git's
    // atomic create, never the preflight above, authorizes the write.
    let create = Cmd::new(RESCUE, cwd, ["update-ref", "--no-deref", "--stdin", "-z"])
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(format!("create refs/heads/{local}\0{oid}\0"))
        .fallback("Git could not create the new branch. Check that the name is still free.");
    let result = driver.exec(create, cancel).await;
    driver.invalidate_after(cwd).await;
    result.map(drop)
}
