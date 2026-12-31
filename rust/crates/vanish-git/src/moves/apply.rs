//! The receiving side: a new worktree with the sent work as it was.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::pin::Pin;

use tokio_util::sync::CancellationToken;

use super::error::MoveError;
use super::exact::write_exact;
use super::no_hooks::{HookSwitches, hookless};
use super::pack::primary_remote;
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

type Capacity = Pin<Box<dyn Future<Output = Result<(), &'static str>> + Send>>;
pub(super) type CheckSpace<'a> = dyn Fn(PathBuf, u64) -> Capacity + Sync + 'a;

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
    /// Cleanup keeps any checkout whose registration cannot be verified.
    pub async fn apply(
        &self,
        input: ApplyInput,
        cancel: &CancellationToken,
    ) -> Result<Applied, MoveError> {
        self.apply_in(input, cancel, None).await
    }

    /// Like [`Self::apply`], checking the destination volumes as Git makes each tree available.
    /// Blob lengths exclude filesystem overhead, checkout filters and local ignored files.
    ///
    /// # Errors
    /// A failed check rolls back the move like any other checkout failure.
    pub async fn apply_with_space<F>(
        &self,
        input: ApplyInput,
        cancel: &CancellationToken,
        check: impl Fn(PathBuf, u64) -> F + Sync,
    ) -> Result<Applied, MoveError>
    where
        F: Future<Output = Result<(), &'static str>> + Send + 'static,
    {
        let space = |path, size| -> Capacity { Box::pin(check(path, size)) };
        self.apply_in(input, cancel, Some(&space)).await
    }

    async fn apply_in(
        &self,
        input: ApplyInput,
        cancel: &CancellationToken,
        space: Option<&CheckSpace<'_>>,
    ) -> Result<Applied, MoveError> {
        let run = Run::new(&self.git, cancel);
        let target = Target::open(run, &input.repo_root).await?;
        if let Some(check) = space {
            // A linked worktree can keep its objects on yet another volume.
            let size = tokio::fs::metadata(&input.bundle_path)
                .await
                .map_err(|error| MoveError::failed("bundle", error))?
                .len();
            check(target.common_dir.clone(), size)
                .await
                .map_err(|why| MoveError::refused("fetch", why))?;
        }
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
            fill(run, &input, &target, &plan, &beside, space).await?;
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

/// The two clones may use different names for their primary. Only a receiver without
/// a choice tries other remotes for missing commits.
async fn fetch_base(run: Run<'_>, input: &ApplyInput, target: &Target) -> Result<(), MoveError> {
    let root = target.root.as_path();
    if is_complete(run, root, &input.bundle_path).await? {
        return Ok(());
    }
    let candidates = if let Some(primary) = primary_remote(run, root).await? {
        vec![primary]
    } else {
        let mut names = parse_remote_names_in_git_order(&run.text(root, ["remote"]).await?);
        let configured = run.configured_remote(root, input.branch.as_deref()).await?;
        names.sort_by_key(|name| (Some(name) != configured.as_ref(), name != "origin"));
        names
    };
    let mut failed = None;
    for remote in candidates {
        let fetch = ["fetch", "--quiet", "--no-recurse-submodules", "--", &remote];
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
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| MoveError::failed("worktree", error))?;
    }
    // Git accepts an existing empty directory. Only an exclusive create can claim it for undo.
    tokio::fs::create_dir(path).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            MoveError::refused(
                "worktree",
                "A checkout already sits where this one would go.",
            )
        } else {
            MoveError::failed("worktree", error)
        }
    })?;
    // Empty at first: hooks can be configured for this very worktree, which can be read only
    // once it exists.
    let add = hookless(&target.root, ["worktree", "add", "--no-checkout"]);
    let add = match branch {
        Some(branch) => add.arg(path).arg(branch),
        None => add.arg("--detach").arg(path).arg(&input.tip),
    };
    if let Err(error) = steady.run(add.envs(&target.env)).await {
        // A failed command is no proof that a registered checkout here would be ours.
        let _ = tokio::fs::remove_dir(path).await;
        return Err(error);
    }
    undo.record_checkout(path, &input.move_id).await?;
    if run.text(path, ["rev-parse", "HEAD"]).await? != input.tip {
        return Err(MoveError::refused(
            "worktree",
            "The branch moved while the handed-off work was being checked out.",
        ));
    }
    Ok(())
}

/// The first tab separates the header from a name that may contain tabs itself.
fn sized_entry(entry: &str) -> Option<(&str, u64)> {
    let (header, path) = entry.split_once('\t')?;
    let mut fields = header.split_ascii_whitespace();
    let size = match fields.nth(1)? {
        "blob" => fields.nth(1)?.parse().ok()?,
        // Each populated submodule is measured in its own repository.
        "tree" | "commit" => 0,
        _ => return None,
    };
    Some((path, size))
}

/// Count a blob once per path. An exact replacement can grow a file but does
/// not require keeping two complete trees on disk.
async fn inspect_tree(
    run: Run<'_>,
    worktree: &Path,
    tree: &str,
    insensitive: bool,
    check: Option<&CheckSpace<'_>>,
    exact: Option<&str>,
) -> Result<bool, MoveError> {
    let mut replacements = HashMap::new();
    let mut unreadable = false;
    if check.is_some()
        && let Some(commit) = exact
    {
        let listing = command(
            worktree,
            ["ls-tree", "-r", "-l", "-z", "--full-tree", commit],
        );
        run.records(listing, 0, |entry| {
            if let Some((path, size)) = sized_entry(entry) {
                replacements.insert(path.to_owned(), size);
            } else {
                unreadable = true;
            }
        })
        .await?;
    }
    let format = if check.is_some() { "-l" } else { "--name-only" };
    let listing = command(worktree, ["ls-tree", "-r", "-t", "-z", format, tree]);
    let mut siblings: Vec<HashSet<String>> = Vec::new();
    let mut collision = false;
    let mut any = false;
    let mut required = 0_u64;
    run.records(listing, 0, |entry| {
        any = true;
        let path = if check.is_some() {
            let Some((path, size)) = sized_entry(entry) else {
                unreadable = true;
                return;
            };
            let exact = replacements.remove(path).unwrap_or_default();
            required = required.saturating_add(size.max(exact));
            path
        } else {
            entry
        };
        if !insensitive {
            return;
        }
        // Include directory names so that A/x and a/y cannot silently become siblings.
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
    if unreadable {
        return Err(MoveError::refused(
            "checkout",
            "Could not read the file sizes of the incoming checkout.",
        ));
    }
    if let Some(check) = check {
        let bytes = replacements
            .into_values()
            .fold(required, u64::saturating_add);
        check(worktree.to_owned(), bytes)
            .await
            .map_err(|why| MoveError::refused("checkout", why))?;
    }
    Ok(any)
}

/// Checks out the sent working tree and its submodules, then sets the index to the staged version,
/// so that changes show as staged or not as they did.
async fn fill(
    run: Run<'_>,
    input: &ApplyInput,
    target: &Target,
    plan: &Plan,
    beside: &Beside,
    space: Option<&CheckSpace<'_>>,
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
    if insensitive {
        inspect_tree(run, worktree, index, true, None, None).await?;
    }
    let has_files = if insensitive || space.is_some() {
        inspect_tree(
            run,
            worktree,
            &input.snapshot,
            insensitive,
            space,
            beside.exact.as_deref(),
        )
        .await?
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
    submodules::check_out(run, worktree, plan, &hooks, space).await?;
    let mut reset = hookless(worktree, [] as [&str; 0]);
    if !has_files {
        reset = reset.args(["-c", "core.sparseCheckout=false"]);
    }
    // By path, which leaves the branch alone: someone may have moved it since.
    let reset = reset.args(["reset", "--quiet", index, "--", "."]);
    run.run(reset.envs(&env)).await.map(drop)
}
