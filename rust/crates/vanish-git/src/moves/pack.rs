//! The sending side: a chat's branch, working tree and subagent branches as one git bundle.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use super::capture::{self, Capture};
use super::error::MoveError;
use super::lfs::{self, CheckoutTrees};
use super::no_hooks::{HookSwitches, hookless};
use super::run::{Run, command};
use super::snapshot::{self, Shape, SnapshotInput};
use super::{MAX_BRANCHES, MAX_BUNDLE_BYTES, MoveGit, MoveRefs};
use crate::checkpoint::IDENTITY;
use crate::git::EnvChanges;
use crate::paths;
use crate::refs::branch_name_from_head_ref;
use crate::text::utf16_floor;

/// UTF-16 units kept of the reason a subagent's work stays behind.
const LEFT_REASON_MAX: usize = 512;

/// What to pack.
#[derive(Debug, Clone, Default)]
pub struct PackInput {
    /// The chat's checkout, or a folder in it; the whole checkout moves.
    pub cwd: PathBuf,
    pub move_id: String,
    /// Where the bundle goes. The folder must exist.
    pub out_dir: PathBuf,
    /// Folders of the project that may be repositories of their own. A move leaves them behind,
    /// so one with uncommitted changes refuses it.
    pub tracked_folders: Vec<TrackedFolder>,
    pub extras: Vec<ExtraWork>,
}

/// A folder the project tracks, and what the user calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedFolder {
    pub path: PathBuf,
    pub name: String,
}

/// Work beside the chat's own: a subagent's checkout, or without `cwd` a branch that an earlier
/// move brought here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraWork {
    /// The branch the work becomes there.
    pub branch: String,
    pub cwd: Option<PathBuf>,
}

/// The work a chat hands off: its branch tip and the working tree on top of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub capture: Capture,
    pub bundle_path: PathBuf,
    pub bundle_bytes: u64,
    /// The branch the work is on; `None` for a detached checkout.
    pub branch: Option<String>,
    /// The branch tip, where the committed work ends.
    pub tip: String,
    /// A commit on top of `tip` holding the working tree, untracked files included.
    pub snapshot: String,
    /// Whether the checkout had staged, unstaged or untracked work.
    pub uncommitted: bool,
    /// The remote whose commits the bundle leaves out, for the receiver to fetch from.
    pub base_remote_url: Option<String>,
    /// Whether the work holds Git LFS pointers; the files they stand for come from the remote.
    pub lfs: bool,
    /// The extra work asked for, in order.
    pub extras: Vec<PackedExtra>,
}

/// What the bundle holds of one [`ExtraWork`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackedExtra {
    pub branch: String,
    pub cwd: Option<PathBuf>,
    /// The branch tip, or a commit on top holding uncommitted work. `None` when there is nothing
    /// the remote or the chat's own work lacks, or when `left` says why it stays behind.
    pub commit: Option<String>,
    pub uncommitted: bool,
    /// Work outside the chat's own history that the receiver can fetch from the remote.
    pub pushed_commit: Option<String>,
    /// The staged version differs, and is the commit before `commit`.
    pub separate_index: bool,
    pub lfs: bool,
    pub left: Option<String>,
}

impl PackedExtra {
    fn nothing(extra: &ExtraWork) -> Self {
        Self {
            branch: extra.branch.clone(),
            cwd: extra.cwd.clone(),
            ..Self::default()
        }
    }

    fn left(extra: &ExtraWork, reason: impl Into<String>) -> Self {
        Self {
            left: Some(reason.into()),
            ..Self::nothing(extra)
        }
    }
}

/// The chat's own checkout, which its subagents' work is compared with.
struct Main<'a> {
    top_level: &'a Path,
    repository: PathBuf,
    snapshot: &'a str,
    remote: Option<&'a str>,
}

/// The commits of one bundle besides the subagents' branches.
struct Bundle<'a> {
    top_level: &'a Path,
    path: &'a Path,
    snapshot: &'a snapshot::Snapshot,
    remote: Option<&'a str>,
    refs: MoveRefs,
    move_id: &'a str,
    env: &'a EnvChanges,
}

impl MoveGit {
    /// Whether `cwd` is a git checkout with a commit, which [`MoveGit::pack`] needs.
    pub async fn can_pack(&self, cwd: &Path, cancel: &CancellationToken) -> bool {
        has_commit(Run::new(&self.git, cancel), cwd)
            .await
            .unwrap_or(false)
    }

    /// Packs the branch and the working tree of `input.cwd` into a bundle: the commits its remote
    /// lacks, and the uncommitted work as commits on top. The checkout stays as it is.
    ///
    /// # Errors
    /// When the checkout has work a bundle cannot carry, when the bundle would be too large, when
    /// a git step fails, and on a cancel.
    pub async fn pack(
        &self,
        input: PackInput,
        cancel: &CancellationToken,
    ) -> Result<Package, MoveError> {
        let run = Run::new(&self.git, cancel);
        if !has_commit(run, &input.cwd).await? {
            return Err(MoveError::NotARepository { cwd: input.cwd });
        }
        let top_level = run.top_level(&input.cwd).await?;
        let (files, checkout, working) = capture::record(run, &top_level).await?;
        let mut captured = Capture {
            main: checkout,
            extras: Vec::new(),
            tracked: input.tracked_folders.clone(),
            branches: Vec::new(),
            files,
        };
        let tip = run.text(&top_level, ["rev-parse", "HEAD"]).await?;
        for folder in &input.tracked_folders {
            require_clean(run, folder, &top_level).await?;
        }
        let branch = run
            .answer(&top_level, ["symbolic-ref", "--quiet", "HEAD"])
            .await?
            .and_then(|head| branch_name_from_head_ref(&head));
        if tip != working.tip || branch.as_deref().unwrap_or("(detached)") != working.branch {
            return Err(MoveError::Changed);
        }
        let env = HookSwitches::read(run, &top_level)
            .await?
            .env(run, Vec::new(), &[]);
        let taken = snapshot::take(
            run,
            SnapshotInput {
                top_level: &top_level,
                tip: &tip,
                working,
                untracked: &captured.files.untracked,
                index: scratch_index(&run.git_dir(&top_level).await?, &input.move_id),
                message: &format!("Vanish handoff {}", input.move_id),
                shape: Shape::Checkout,
                env: env.clone(),
            },
        )
        .await?;
        let base = if let Some(name) = primary_remote(run, &top_level).await? {
            let url = run
                .text(&top_level, ["remote", "get-url", "--", &name])
                .await?;
            Some((name, url))
        } else {
            // Without a choice, the receiver is most likely to have origin too.
            let configured = run.configured_remote(&top_level, branch.as_deref()).await?;
            let names = ["origin".to_owned()].into_iter().chain(configured);
            run.first_remote(&top_level, names).await?
        };
        let remote = base.as_ref().map(|(name, _)| name.as_str());
        let lfs = lfs::require_on_remote(
            run,
            &top_level,
            &tip,
            remote,
            &[&taken.tip_tree, &taken.index_tree, &taken.tree],
            Some(CheckoutTrees {
                index: &taken.index_tree,
                working: &taken.tree,
            }),
        )
        .await?;
        let main = Main {
            top_level: &top_level,
            repository: run.common_dir(&top_level).await?,
            snapshot: &taken.commit,
            remote,
        };
        let mut extras = pack_extras(run, &main, &input, branch_limit(&tip), &mut captured).await?;

        let bundle_path = paths::join(&input.out_dir, format!("{}.bundle", input.move_id));
        let bundle = Bundle {
            top_level: &top_level,
            path: &bundle_path,
            snapshot: &taken,
            remote,
            refs: MoveRefs::new(&input.move_id),
            move_id: &input.move_id,
            env: &env,
        };
        let mut bundle_bytes = bundle.write(run, &extras).await?;
        // The chat's own work moves even when its subagents' work does not fit beside it.
        if bundle_bytes > MAX_BUNDLE_BYTES && extras.iter().any(|extra| extra.commit.is_some()) {
            for extra in extras.iter_mut().filter(|extra| extra.commit.is_some()) {
                extra.commit = None;
                extra.uncommitted = false;
                extra.lfs = false;
                extra.left =
                    Some("It did not fit in the move beside the thread's own work.".to_owned());
            }
            bundle_bytes = bundle.write(run, &extras).await?;
        }
        if bundle_bytes > MAX_BUNDLE_BYTES {
            let _ = tokio::fs::remove_file(&bundle_path).await;
            return Err(MoveError::TooLarge { bundle_bytes });
        }
        if let Err(error) = self.revalidate(&captured, cancel).await {
            let _ = tokio::fs::remove_file(&bundle_path).await;
            return Err(error);
        }
        Ok(Package {
            capture: captured,
            base_remote_url: base.map(|(_, url)| url),
            uncommitted: taken.uncommitted,
            snapshot: taken.commit,
            bundle_path,
            bundle_bytes,
            branch,
            tip,
            lfs,
            extras,
        })
    }
}

pub(super) async fn primary_remote(run: Run<'_>, root: &Path) -> Result<Option<String>, MoveError> {
    crate::homes::explicit_primary(run.git, root, run.cancel)
        .await
        .map_err(|error| {
            if run.cancel.is_cancelled() {
                MoveError::Cancelled
            } else {
                MoveError::refused("config", error.detail)
            }
        })
}

async fn has_commit(run: Run<'_>, cwd: &Path) -> Result<bool, MoveError> {
    match run.succeeds(cwd, ["rev-parse", "--verify", "HEAD"]).await {
        Err(MoveError::Cancelled) => Err(MoveError::Cancelled),
        // As when the folder is gone.
        found => Ok(found.unwrap_or(false)),
    }
}

/// Paths may contain newlines. Accept only an unambiguous three-line answer, otherwise
/// ask separately as on older Git versions.
fn child_paths(output: &str) -> Option<(PathBuf, PathBuf)> {
    let mut fields = output.strip_suffix('\n')?.split('\n');
    let root = Path::new(fields.next()?);
    let common = Path::new(fields.next()?);
    let tip = fields.next()?;
    (fields.next().is_none()
        && !output.contains('\r')
        && root.is_absolute()
        && common.is_absolute()
        && matches!(tip.len(), 40 | 64)
        && tip.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then(|| (root.to_owned(), common.to_owned()))
}

pub(super) async fn child_checkout(
    run: Run<'_>,
    cwd: &Path,
) -> Result<Option<(PathBuf, PathBuf)>, MoveError> {
    if run.cancel.is_cancelled() {
        return Err(MoveError::Cancelled);
    }
    if !tokio::fs::try_exists(cwd).await.unwrap_or(false) {
        return Ok(None);
    }
    let probe = command(
        cwd,
        [
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-common-dir",
            "--verify",
            "HEAD",
        ],
    )
    .allow_failure();
    match run.run(probe).await {
        Ok(output)
            if output.exit_code == 0 && !output.stdout_truncated && !output.stdout_invalid_utf8 =>
        {
            if let Some(paths) = child_paths(&output.stdout) {
                return Ok(Some(paths));
            }
        }
        Err(MoveError::Cancelled) => return Err(MoveError::Cancelled),
        _ => {}
    }
    if !has_commit(run, cwd).await? {
        return Ok(None);
    }
    let root = run.top_level(cwd).await?;
    let common = run.common_dir(&root).await?;
    Ok(Some((root, common)))
}

/// How many branches fit on the command line that joins them: Windows ends it at 32,767
/// characters, and a SHA-256 id takes 68 of them.
fn branch_limit(tip: &str) -> usize {
    if cfg!(windows) && tip.len() == 64 {
        450
    } else {
        MAX_BRANCHES
    }
}

fn scratch_index(git_dir: &Path, id: &str) -> PathBuf {
    git_dir.join(format!("vanish-move-index-{id}"))
}

pub(super) async fn require_clean(
    run: Run<'_>,
    folder: &TrackedFolder,
    packed: &Path,
) -> Result<(), MoveError> {
    let is_present = tokio::fs::try_exists(&folder.path)
        .await
        .map_err(|error| MoveError::failed("status", error))?;
    if !is_present {
        return Ok(());
    }
    let is_separate = match run.find_top_level(&folder.path).await? {
        Some(top_level) => top_level != packed,
        None => false,
    };
    if !is_separate || !run.has_changes(&folder.path).await? {
        return Ok(());
    }
    Err(MoveError::refused(
        "status",
        format!(
            "Tracked repository {} has uncommitted changes that a move would leave behind. Commit and push them there, then move again.",
            folder.name
        ),
    ))
}

/// Packs each extra. One that cannot travel stays behind with its reason; the chat still moves.
async fn pack_extras(
    run: Run<'_>,
    main: &Main<'_>,
    input: &PackInput,
    limit: usize,
    captured: &mut Capture,
) -> Result<Vec<PackedExtra>, MoveError> {
    let mut extras = Vec::with_capacity(input.extras.len());
    let mut carried = 0;
    for (index, extra) in input.extras.iter().enumerate() {
        if carried >= limit {
            let reason = format!("A move carries at most {limit} subagent branches.");
            extras.push(PackedExtra::left(extra, reason));
            continue;
        }
        let id = format!("{}-{index}", input.move_id);
        let packed = match pack_extra(run, main, extra, &id, captured).await {
            Ok(packed) => packed,
            Err(error @ (MoveError::Cancelled | MoveError::Changed)) => return Err(error),
            Err(error) => {
                let reason = error.to_string();
                let end = utf16_floor(&reason, LEFT_REASON_MAX);
                PackedExtra::left(extra, &reason[..end])
            }
        };
        carried += usize::from(packed.commit.is_some());
        extras.push(packed);
    }
    Ok(extras)
}

/// What another checkout adds to the bundle: nothing when the remote or the chat's work has it.
async fn pack_extra(
    run: Run<'_>,
    main: &Main<'_>,
    extra: &ExtraWork,
    id: &str,
    captured: &mut Capture,
) -> Result<PackedExtra, MoveError> {
    let Some(cwd) = &extra.cwd else {
        let packed = pack_branch(run, main, extra).await?;
        if let Some(commit) = &packed.commit {
            captured
                .branches
                .push((format!("refs/heads/{}", extra.branch), commit.clone()));
        }
        return Ok(packed);
    };
    let Some((top_level, repository)) = child_checkout(run, cwd).await? else {
        return Ok(PackedExtra::left(
            extra,
            "The checkout is no longer available.",
        ));
    };
    if top_level == main.top_level {
        return Ok(PackedExtra::nothing(extra));
    }
    if repository != main.repository {
        return Ok(PackedExtra::left(
            extra,
            "It is a checkout of another repository.",
        ));
    }
    let (files, checkout, working) = capture::record(run, &top_level).await?;
    captured.extras.push(checkout);
    let tip = run.text(&top_level, ["rev-parse", "HEAD"]).await?;
    if tip != working.tip {
        return Err(MoveError::Changed);
    }
    let hooks = HookSwitches::read(run, &top_level).await?;
    let taken = snapshot::take(
        run,
        SnapshotInput {
            top_level: &top_level,
            tip: &tip,
            working,
            untracked: &files.untracked,
            index: scratch_index(&run.git_dir(&top_level).await?, id),
            message: "Uncommitted work when its thread moved",
            shape: Shape::Branch,
            env: hooks.env(run, Vec::new(), &[]),
        },
    )
    .await;
    captured.files.include(&top_level, files);
    let taken = taken?;
    if !taken.uncommitted {
        let is_in_chat = run.is_ancestor(main.top_level, &taken.commit, main.snapshot);
        if is_in_chat.await? {
            return Ok(PackedExtra::nothing(extra));
        }
        if let Some(remote) = main.remote {
            let remotes = format!("--remotes={remote}");
            let unpushed = ["rev-list", "-n", "1", &taken.commit, "--not", &remotes];
            if run.text(main.top_level, unpushed).await?.is_empty() {
                return Ok(PackedExtra {
                    pushed_commit: Some(taken.commit),
                    ..PackedExtra::nothing(extra)
                });
            }
        }
    }
    let trees = [&*taken.tip_tree, &taken.index_tree, &taken.tree];
    let lfs = lfs::require_on_remote(run, &top_level, &tip, main.remote, &trees, None).await?;
    Ok(PackedExtra {
        commit: Some(taken.commit),
        uncommitted: taken.uncommitted,
        separate_index: taken.staged.is_some(),
        lfs,
        ..PackedExtra::nothing(extra)
    })
}

/// A branch that an earlier move brought here.
async fn pack_branch(
    run: Run<'_>,
    main: &Main<'_>,
    extra: &ExtraWork,
) -> Result<PackedExtra, MoveError> {
    let name = format!("refs/heads/{}", extra.branch);
    let found = ["rev-parse", "--verify", "--quiet", &name];
    let Some(commit) = run.answer(main.top_level, found).await? else {
        return Ok(PackedExtra::left(
            extra,
            "The branch no longer exists here.",
        ));
    };
    let trees = [commit.as_str()];
    let lfs =
        lfs::require_on_remote(run, main.top_level, &commit, main.remote, &trees, None).await?;
    Ok(PackedExtra {
        commit: Some(commit),
        lfs,
        ..PackedExtra::nothing(extra)
    })
}

impl Bundle<'_> {
    /// Writes the bundle and returns its size. The refs it is made from are gone afterwards.
    async fn write(&self, run: Run<'_>, extras: &[PackedExtra]) -> Result<u64, MoveError> {
        let mut refs = vec![(&self.refs.snapshot, self.snapshot.commit.clone())];
        if let Some(staged) = &self.snapshot.staged {
            refs.push((&self.refs.index, staged.clone()));
        }
        if let Some(exact) = &self.snapshot.exact {
            refs.push((&self.refs.exact, exact.clone()));
        }
        let tips: BTreeSet<&str> = extras
            .iter()
            .filter_map(|extra| extra.commit.as_deref())
            .collect();
        if !tips.is_empty() {
            refs.push((&self.refs.branches, self.join(run, &tips).await?));
        }
        let written = self.write_refs(run, &refs).await;
        // Also after a cancel, and after a failure that left some of the refs.
        let steady = CancellationToken::new();
        let _ = self
            .refs
            .delete(Run::new(run.git, &steady), self.top_level, self.env)
            .await;
        written?;
        let info = tokio::fs::metadata(self.path).await;
        info.map(|info| info.len())
            .map_err(|error| MoveError::Step {
                step: "bundle".to_owned(),
                detail: Some("The bundle was not written.".to_owned()),
                source: Some(Box::new(error.into())),
            })
    }

    async fn write_refs(&self, run: Run<'_>, refs: &[(&String, String)]) -> Result<(), MoveError> {
        let changes: String = refs
            .iter()
            .map(|(name, commit)| format!("update {name}\0{commit}\0\0"))
            .collect();
        let update = hookless(self.top_level, ["update-ref", "-z", "--stdin"])
            .envs(self.env)
            .stdin(changes);
        run.run(update).await?;
        let mut bundle = command(
            self.top_level,
            [
                "-c",
                "pack.threads=1",
                "-c",
                "pack.windowMemory=32m",
                "bundle",
                "create",
            ],
        )
        .arg(self.path)
        .args(refs.iter().map(|(name, _)| name));
        if let Some(remote) = self.remote {
            // Only what the remote lacks: the receiver fetches the rest from it.
            bundle = bundle.args(["--not", &format!("--remotes={remote}")]);
        }
        run.run(bundle).await.map(drop)
    }

    /// One commit with every branch tip as a parent. It keeps each of them in the bundle, also
    /// one that git would leave out because the remote has it by now.
    async fn join(&self, run: Run<'_>, tips: &BTreeSet<&str>) -> Result<String, MoveError> {
        let message = format!("Vanish handoff branches {}", self.move_id);
        let identity = IDENTITY.map(|(name, value)| (name.into(), Some(value.into())));
        let commit = hookless(self.top_level, ["commit-tree", &self.snapshot.tree])
            .args(tips.iter().flat_map(|tip| ["-p", tip]))
            .args(["-m", &message])
            .envs(self.env)
            .envs(&identity);
        Ok(run.run(commit).await?.stdout.trim().to_owned())
    }
}

#[test]
fn child_probe_keeps_spaces_and_rejects_ambiguous_paths() {
    let root = std::env::temp_dir().join("child tree ");
    let common = root.join(".git");
    let output = format!(
        "{}\n{}\n{}\n",
        root.display(),
        common.display(),
        "1".repeat(64)
    );
    assert_eq!(child_paths(&output), Some((root, common)));
    assert!(child_paths(&output.replace("child", "child\nnext")).is_none());
    assert!(child_paths(&output.replace("child", "child\r")).is_none());
    assert!(child_paths(&output.replace(&"1".repeat(64), "HEAD")).is_none());
    assert!(child_paths(&format!("--path-format=absolute\n{output}")).is_none());
}
