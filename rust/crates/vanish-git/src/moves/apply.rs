//! The receiving side: a new worktree with the sent work as it was.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use super::error::MoveError;
use super::exact::write_exact;
use super::no_hooks::{HookSwitches, hookless};
use super::run::{Run, command};
use super::submodules::{self, Plan};
use super::undo::{Applied, BranchChange, Undo};
use super::{MOVED_BRANCH_PREFIX, MoveGit, MoveRefs};
use crate::error::VcsError;
use crate::git::EnvChanges;
use crate::included;
use crate::moves::error::StepCause;
use crate::refs::parse_remote_names_in_git_order;
use crate::sync::fetch_failure_detail;
use crate::worktree::SubmoduleMode;

/// What to apply, as [`super::Package`] describes it.
#[derive(Debug, Clone, Default)]
pub struct ApplyInput {
    pub repo_root: PathBuf,
    /// Where the new worktree goes. Nothing may be there yet.
    pub worktree_path: PathBuf,
    pub move_id: String,
    pub bundle_path: PathBuf,
    pub branch: Option<String>,
    pub tip: String,
    pub snapshot: String,
    /// The project's setting here; `None` uses the `vanish.json` of the commit checked out in
    /// `repo_root`.
    pub submodules: Option<SubmoduleMode>,
    pub extras: Vec<AppliedBranch>,
}

/// A commit the bundle also holds, to become a branch here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedBranch {
    /// Starts with [`MOVED_BRANCH_PREFIX`].
    pub branch: String,
    pub commit: String,
}

/// The repository the move arrives in.
#[derive(Debug)]
pub(super) struct Target {
    pub(super) root: PathBuf,
    pub(super) common_dir: PathBuf,
    hooks: HookSwitches,
    pub(super) env: EnvChanges,
}

/// The commits of the bundle besides the snapshot.
#[derive(Debug, Default)]
struct Beside {
    /// The staged version, when it is not the tip's.
    staged: Option<String>,
    /// Changed files that must be written byte for byte.
    exact: Option<String>,
}

impl Target {
    pub(super) async fn open(run: Run<'_>, repo_root: &Path) -> Result<Self, MoveError> {
        let root = run.top_level(repo_root).await?;
        let common_dir = run.common_dir(&root).await?;
        let hooks = HookSwitches::read(run, &root).await?;
        let env = hooks.env(run, Vec::new(), &[]);
        Ok(Self {
            root,
            common_dir,
            hooks,
            env,
        })
    }
}

impl MoveGit {
    /// Applies a package: a new worktree on its branch, with the working tree and the index as
    /// they were. A branch that is checked out here already stays there, and the work arrives
    /// detached.
    ///
    /// Await it to its end, also after a cancel: only then has what it did been taken back.
    ///
    /// # Errors
    /// When the bundle or a branch here does not fit, when a git step fails, and on a cancel.
    /// Nothing is left behind.
    pub async fn apply(
        &self,
        input: ApplyInput,
        cancel: &CancellationToken,
    ) -> Result<Applied, MoveError> {
        let run = Run::new(&self.git, cancel);
        let target = Target::open(run, &input.repo_root).await?;
        let mut undo = Undo::new(self, &target);
        let applied = async {
            let beside = fetch(run, &input, &target, &mut undo).await?;
            // Before any branch or folder is touched.
            let plan = submodules::plan(
                run,
                &target.root,
                &input.snapshot,
                &input.tip,
                input.branch.as_deref(),
                input.submodules,
            )
            .await?;
            let branch = self.claim(run, &input, &target, &mut undo, cancel).await?;
            fill(run, &input, &target, &plan, &beside).await?;
            // Secrets stay where they are; this computer's own checkout has its own.
            included::copy(
                &self.git,
                &target.root,
                &input.worktree_path,
                |_, _| {},
                cancel,
            )
            .await;
            undo.delete_refs().await;
            if cancel.is_cancelled() {
                return Err(MoveError::Cancelled);
            }
            Ok(branch)
        }
        .await;
        match applied {
            Ok(branch) => Ok(Applied { branch, undo }),
            Err(error) => {
                undo.run().await;
                Err(error)
            }
        }
    }

    /// Moves the branches and creates the empty worktree, one move at a time per repository. The
    /// slow part, filling the worktree, then needs no lock.
    async fn claim(
        &self,
        run: Run<'_>,
        input: &ApplyInput,
        target: &Target,
        undo: &mut Undo,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, MoveError> {
        let _claim = self
            .locks
            .lock(target.common_dir.clone(), cancel)
            .await
            .map_err(|_| MoveError::Cancelled)?;
        // A git command that changes a branch or registers a worktree is not cut off: whether it
        // had done so already could not be told.
        let steady = CancellationToken::new();
        let steady = Run::new(&self.git, &steady);
        let claimed = async {
            let branch = move_branches(run, steady, input, target, undo).await?;
            add_worktree(run, steady, input, target, branch.as_deref(), undo).await?;
            Ok(branch)
        }
        .await;
        if claimed.is_err() {
            undo.run_claimed().await;
        }
        claimed
    }
}

/// Brings the bundle's commits here and checks them.
async fn fetch(
    run: Run<'_>,
    input: &ApplyInput,
    target: &Target,
    undo: &mut Undo,
) -> Result<Beside, MoveError> {
    let root = target.root.as_path();
    let refs = MoveRefs::new(&input.move_id);
    fetch_base(run, input, target).await?;
    let heads = command(root, ["bundle", "list-heads"])
        .arg(&input.bundle_path)
        .args([&refs.index, &refs.exact])
        .allow_failure();
    let heads = run.run(heads).await?.stdout;
    let has = |name: &str| {
        let mut names = heads.lines().filter_map(|line| line.split_once(' '));
        names.any(|(_, head)| head.trim_end() == name)
    };
    // Before the fetch, which can leave some of them when it fails.
    undo.refs = Some(refs.clone());
    let mut wanted = vec![&refs.snapshot];
    wanted.extend(
        [&refs.index, &refs.exact]
            .into_iter()
            .filter(|name| has(name)),
    );
    wanted.extend((!input.extras.is_empty()).then_some(&refs.branches));
    let fetch = ["fetch", "--quiet", "--no-tags", "--no-recurse-submodules"];
    let fetch = hookless(root, fetch)
        .arg(&input.bundle_path)
        // Forced: a try that a crash cut off leaves these refs, and a retry packs new commits.
        .args(wanted.iter().map(|name| format!("+{name}:{name}")))
        .envs(&target.env);
    run.run(fetch).await?;

    let unfit = |detail: &str| MoveError::refused("fetch", detail);
    let lineage = lineage_of(run, root, &refs.snapshot).await?;
    if lineage.split(' ').next() != Some(input.snapshot.as_str()) {
        return Err(unfit(
            "The bundle does not hold the snapshot it was sent with.",
        ));
    }
    // The snapshot is the working tree on top of the tip, and of nothing else.
    if lineage != format!("{} {}", input.snapshot, input.tip) {
        return Err(unfit(
            "The snapshot was not made on the commit it was sent with.",
        ));
    }
    let mut beside = Beside::default();
    for (name, commit) in [
        (&refs.index, &mut beside.staged),
        (&refs.exact, &mut beside.exact),
    ] {
        if !has(name) {
            continue;
        }
        let lineage = lineage_of(run, root, name).await?;
        let found = lineage
            .strip_suffix(input.tip.as_str())
            .and_then(|rest| rest.strip_suffix(' '))
            .filter(|commit| !commit.contains(' '))
            .ok_or_else(|| {
                unfit("The staged changes were not made on the commit they were sent with.")
            })?;
        *commit = Some(found.to_owned());
    }
    if !input.extras.is_empty() {
        let lineage = lineage_of(run, root, &refs.branches).await?;
        let sent: HashSet<&str> = lineage.split(' ').skip(1).collect();
        for extra in &input.extras {
            let name = format!("refs/heads/{}", extra.branch);
            if !sent.contains(extra.commit.as_str())
                || !extra.branch.starts_with(MOVED_BRANCH_PREFIX)
                || !run.succeeds(root, ["check-ref-format", &name]).await?
            {
                return Err(unfit(
                    "The bundle does not hold the subagent work it was sent with.",
                ));
            }
        }
    }
    Ok(beside)
}

/// The commit a ref names, followed by its parents.
async fn lineage_of(run: Run<'_>, root: &Path, name: &str) -> Result<String, MoveError> {
    run.text(root, ["rev-list", "--parents", "-n", "1", name])
        .await
}

async fn is_complete(run: Run<'_>, root: &Path, bundle: &Path) -> Result<bool, MoveError> {
    let verify = command(root, ["bundle", "verify"])
        .arg(bundle)
        .allow_failure();
    let verified = run.run(verify).await?;
    // Any other failure says nothing about the commits here.
    if verified.exit_code == 0 || verified.stderr.contains("prerequisite commits") {
        return Ok(verified.exit_code == 0);
    }
    Err(Run::failed(root, "bundle", &verified))
}

/// Fetches the commits the bundle builds on when they are missing. The sender's remote has them;
/// the branch may not be known here yet, so every remote is tried, the likely ones first.
async fn fetch_base(run: Run<'_>, input: &ApplyInput, target: &Target) -> Result<(), MoveError> {
    let root = target.root.as_path();
    if is_complete(run, root, &input.bundle_path).await? {
        return Ok(());
    }
    let remotes = parse_remote_names_in_git_order(&run.text(root, ["remote"]).await?);
    let configured = run.configured_remote(root, input.branch.as_deref()).await?;
    let mut tried = HashSet::new();
    let mut failed = None;
    let candidates = configured
        .into_iter()
        .chain(["origin".to_owned()])
        .filter(|name| remotes.contains(name))
        .chain(remotes.iter().cloned());
    for remote in candidates {
        if !tried.insert(remote.clone()) {
            continue;
        }
        let fetch = ["fetch", "--quiet", "--no-recurse-submodules", &remote];
        let fetch = hookless(root, fetch).envs(&target.env).allow_failure();
        let reason = match run.run(fetch).await {
            Ok(fetched) if fetched.exit_code == 0 => None,
            Ok(fetched) => {
                Some(fetch_failure_detail(&fetched.stderr).unwrap_or("Git ended with an error."))
            }
            // A remote that stops answering does not keep the others from being tried.
            Err(error) if is_timeout(&error) => Some("Git did not finish in time."),
            Err(error) => return Err(error),
        };
        if is_complete(run, root, &input.bundle_path).await? {
            return Ok(());
        }
        if let (None, Some(reason)) = (&failed, reason) {
            failed = Some(MoveError::BaseNotFetched { remote, reason });
        }
    }
    Err(failed.unwrap_or(MoveError::MissingBase))
}

fn is_timeout(error: &MoveError) -> bool {
    matches!(
        error,
        MoveError::Step { source: Some(cause), .. }
            if matches!(**cause, StepCause::Git(VcsError::Timeout { .. }))
    )
}

/// The full ref names of the branches that a worktree of the repository has checked out.
pub(super) async fn checked_out_branches(
    run: Run<'_>,
    root: &Path,
) -> Result<HashSet<String>, MoveError> {
    let mut branches = HashSet::new();
    let list = command(root, ["worktree", "list", "--porcelain", "-z"]);
    run.records(list, 0, |field| {
        if let Some(branch) = field.strip_prefix("branch ") {
            branches.insert(branch.to_owned());
        }
    })
    .await?;
    Ok(branches)
}

/// Creates the sent branches, or moves them forward. Returns the branch for the new worktree: the
/// sent one, unless a checkout here has it, whatever its commit there.
async fn move_branches(
    run: Run<'_>,
    steady: Run<'_>,
    input: &ApplyInput,
    target: &Target,
    undo: &mut Undo,
) -> Result<Option<String>, MoveError> {
    let root = target.root.as_path();
    let checked_out = checked_out_branches(run, root).await?;
    let mut own = input.branch.as_deref();
    let branches = input
        .extras
        .iter()
        .map(|extra| (extra.branch.as_str(), extra.commit.as_str()))
        .chain(own.map(|branch| (branch, input.tip.as_str())));
    for (branch, commit) in branches {
        let name = format!("refs/heads/{branch}");
        let previous = run
            .answer(root, ["rev-parse", "--verify", "--quiet", &name])
            .await?;
        let is_there = previous.as_deref() == Some(commit);
        if checked_out.contains(&name) {
            if own == Some(branch) {
                own = None;
            } else if !is_there {
                return Err(MoveError::BranchCheckedOut {
                    branch: branch.to_owned(),
                });
            }
            continue;
        }
        if is_there {
            continue;
        }
        if let Some(previous) = &previous
            && !run.is_ancestor(root, previous, commit).await?
        {
            return Err(MoveError::BranchDiverged {
                branch: branch.to_owned(),
            });
        }
        // An empty old value means that the branch must not exist.
        let expected = previous.as_deref().unwrap_or_default();
        let update = hookless(root, ["update-ref", &name, commit, expected]).envs(&target.env);
        steady.run(update).await?;
        // Only once it is done: a change that someone else made is theirs.
        undo.branches.push(BranchChange {
            name,
            previous,
            commit: commit.to_owned(),
        });
    }
    Ok(own.map(str::to_owned))
}

async fn add_worktree(
    run: Run<'_>,
    steady: Run<'_>,
    input: &ApplyInput,
    target: &Target,
    branch: Option<&str>,
    undo: &mut Undo,
) -> Result<(), MoveError> {
    let path = input.worktree_path.as_path();
    // Undoing removes the folder by force, so it must never be one that was there before.
    if tokio::fs::try_exists(path).await.unwrap_or(true) {
        return Err(MoveError::refused(
            "worktree",
            "A checkout already sits where this one would go.",
        ));
    }
    // Before git runs, which can leave a worktree when it fails.
    undo.worktree = Some(path.to_path_buf());
    // Empty at first: hooks can be configured for this very worktree, which can be read only
    // once it exists.
    let add = hookless(&target.root, ["worktree", "add", "--no-checkout"]);
    let add = match branch {
        Some(branch) => add.arg(path).arg(branch),
        None => add.arg("--detach").arg(path).arg(&input.tip),
    };
    steady.run(add.envs(&target.env)).await?;
    if run.text(path, ["rev-parse", "HEAD"]).await? != input.tip {
        return Err(MoveError::refused(
            "worktree",
            "The branch moved while the handed-off work was being checked out.",
        ));
    }
    Ok(())
}

/// An insensitive disk can collapse two names even when Git reports a successful checkout.
/// Include directory names so that A/x and a/y cannot silently become siblings.
async fn check_case(run: Run<'_>, worktree: &Path, tree: &str) -> Result<bool, MoveError> {
    let listing = command(worktree, ["ls-tree", "-r", "-t", "-z", "--name-only", tree]);
    let mut siblings: Vec<HashSet<String>> = Vec::new();
    let mut collision = false;
    run.records(listing, 0, |path| {
        let depth = path.bytes().filter(|byte| *byte == b'/').count();
        let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
        // ls-tree visits a directory just before its children.
        siblings.resize_with(depth + 1, HashSet::new);
        collision |= !siblings[depth].insert(name.to_lowercase());
    })
    .await?;
    if collision {
        return Err(MoveError::refused(
            "checkout",
            "The destination cannot preserve names that differ only by case. Rename the conflicting files or directories and move again.",
        ));
    }
    Ok(!siblings.is_empty())
}

/// Checks out the sent working tree and its submodules, then sets the index to the staged version,
/// so that changes show as staged or not as they did.
async fn fill(
    run: Run<'_>,
    input: &ApplyInput,
    target: &Target,
    plan: &Plan,
    beside: &Beside,
) -> Result<(), MoveError> {
    let worktree = input.worktree_path.as_path();
    let hooks = target
        .hooks
        .clone()
        .and(run, command(worktree, [] as [&str; 0]))
        .await?;
    // LFS files arrive as pointers. Without a filter nothing is downloaded from an address that
    // the sent `.lfsconfig` names, and a computer without git-lfs can check them out too.
    let env = hooks.env(
        run,
        vec![("GIT_LFS_SKIP_SMUDGE".into(), Some("1".into()))],
        &[
            ("filter.lfs.smudge", ""),
            ("filter.lfs.process", ""),
            ("filter.lfs.required", "false"),
        ],
    );
    let index = beside.staged.as_deref().unwrap_or(&input.tip);
    // The empty worktree already has .git. Test the actual destination volume.
    let insensitive = tokio::fs::try_exists(worktree.join(".GIT"))
        .await
        .map_err(|error| MoveError::failed("checkout", error))?;
    let has_files = if insensitive {
        check_case(run, worktree, index).await?;
        check_case(run, worktree, &input.snapshot).await?
    } else {
        let files = ["ls-tree", "-z", "--name-only", &input.snapshot];
        !run.run(command(worktree, files)).await?.stdout.is_empty()
    };
    if has_files {
        let checkout = [
            "checkout",
            "--no-overlay",
            // Sent files outside a sparse checkout's patterns are written too.
            "--ignore-skip-worktree-bits",
            &input.snapshot,
            "--",
            ".",
        ];
        run.run(hookless(worktree, checkout).envs(&env)).await?;
    }
    if let Some(exact) = &beside.exact {
        write_exact(run, worktree, exact, &env).await?;
    }
    submodules::check_out(run, worktree, plan, &hooks).await?;
    let mut reset = hookless(worktree, [] as [&str; 0]);
    if !has_files {
        reset = reset.args(["-c", "core.sparseCheckout=false"]);
    }
    // By path, which leaves the branch alone: someone may have moved it since.
    let reset = reset.args(["reset", "--quiet", index, "--", "."]);
    run.run(reset.envs(&env)).await.map(drop)
}
