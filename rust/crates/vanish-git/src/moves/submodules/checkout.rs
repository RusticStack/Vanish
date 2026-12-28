//! Clones the planned submodules into a new worktree. Each keeps its git directory below the
//! worktree's own, so the repository's config stays as it is and removing the worktree removes all.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::time::Instant;

use super::declared::{read_gitmodules, resolve_url};
use super::plan::{Plan, Planned, refuse_overlaps};
use super::{MAX_DEPTH, display_path, refused, short, tree_gitlinks};
use crate::error::VcsError;
use crate::git::{EnvChanges, GitCommand};
use crate::moves::apply::CheckSpace;
use crate::moves::error::{MoveError, StepCause};
use crate::moves::lfs;
use crate::moves::no_hooks::{HookSwitches, hookless};
use crate::moves::run::{Run, command, status};
use crate::paths;

/// All submodules of a move share this long.
const TIMEOUT: Duration = Duration::from_secs(120);

/// The branch of a clone before its remote's is known, and of the probe for its hooks.
const PROBE_BRANCH: &str = "vanish-move-init";

/// An address that arrived with the move must not prompt, download LFS files, or use a transport
/// that git allows only for what the user typed.
const NETWORK_ENV: [(&str, &str); 7] = [
    ("GCM_INTERACTIVE", "never"),
    ("GIT_ASKPASS", ""),
    ("GIT_LFS_SKIP_SMUDGE", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("SSH_ASKPASS", ""),
    ("SSH_ASKPASS_REQUIRE", "never"),
    ("GIT_PROTOCOL_FROM_USER", "0"),
];

/// The checkout whose submodules are being filled in.
struct Parent<'a> {
    dir: &'a Path,
    git_dir: PathBuf,
    hooks: &'a HookSwitches,
    prefix: &'a str,
    depth: usize,
}

struct Checkouts<'a> {
    run: Run<'a>,
    space: Option<&'a CheckSpace<'a>>,
    recursive: bool,
    deadline: Instant,
}

/// Checks out the planned submodules in `worktree` and verifies each one.
pub(in crate::moves) async fn check_out(
    run: Run<'_>,
    worktree: &Path,
    plan: &Plan,
    hooks: &HookSwitches,
    space: Option<&CheckSpace<'_>>,
) -> Result<(), MoveError> {
    if plan.submodules.is_empty() {
        return Ok(());
    }
    let checkouts = Checkouts {
        run,
        space,
        recursive: plan.recursive,
        deadline: Instant::now() + TIMEOUT,
    };
    checkouts
        .fill(worktree, &plan.submodules, hooks, "", 0)
        .await
}

impl Checkouts<'_> {
    async fn fill(
        &self,
        dir: &Path,
        submodules: &[Planned],
        hooks: &HookSwitches,
        prefix: &str,
        depth: usize,
    ) -> Result<(), MoveError> {
        if depth > MAX_DEPTH {
            return Err(refused(format!(
                "Submodule nesting at {prefix} is too deep to check out."
            )));
        }
        refuse_overlaps(submodules, prefix)?;
        let parent = Parent {
            dir,
            git_dir: self.run.git_dir(dir).await?,
            hooks,
            prefix,
            depth,
        };
        for submodule in submodules {
            self.fill_one(&parent, submodule).await?;
        }
        Ok(())
    }

    async fn fill_one(&self, parent: &Parent<'_>, submodule: &Planned) -> Result<(), MoveError> {
        let run = self.run;
        let display = display_path(parent.prefix, &submodule.path);
        let one = One {
            checkouts: self,
            submodule,
            display: &display,
            dir: paths::join(parent.dir, &submodule.path),
        };
        {
            let (dir, git_dir) = (parent.dir.to_path_buf(), parent.git_dir.clone());
            let (submodule, display) = (submodule.clone(), display.clone());
            tokio::task::spawn_blocking(move || {
                refuse_unsafe_paths(&dir, &git_dir, &submodule, &display)
            })
            .await
            // The task only fails if the runtime is shutting down.
            .map_err(|_| MoveError::Cancelled)??;
        }
        let git_dir = paths::join(&parent.git_dir, format!("modules/{}", submodule.name));
        let hooks = probe_hooks(run, parent, &git_dir, &submodule.url).await?;
        one.clone_unchecked(parent.dir, &git_dir, &hooks).await?;
        // The clone's real config, which can name hooks for its own directory and branch.
        let hooks = hooks.and(run, command(&one.dir, [] as [&str; 0])).await?;
        one.check_out(&hooks).await?;
        one.verify().await?;
        if self.recursive {
            let nested = self.plan_nested(&one).await?;
            if !nested.is_empty() {
                Box::pin(self.fill(&one.dir, &nested, &hooks, &display, parent.depth + 1)).await?;
            }
        }
        Ok(())
    }

    async fn plan_nested(&self, parent: &One<'_>) -> Result<Vec<Planned>, MoveError> {
        let gitlinks = tree_gitlinks(self.run, &parent.dir, "HEAD").await?;
        if gitlinks.is_empty() {
            return Ok(Vec::new());
        }
        let declared = read_gitmodules(self.run, &parent.dir, "HEAD").await?;
        let mut nested = Vec::new();
        for (path, commit) in gitlinks {
            let Some(declaration) = declared.get(&path) else {
                continue;
            };
            let raw_url = declaration.url()?;
            if declaration.update_none {
                continue;
            }
            let display = display_path(parent.display, &path);
            nested.push(Planned {
                name: declaration.name.clone(),
                url: resolve_url(Some(&parent.submodule.url), raw_url, &display, None)?,
                path,
                commit,
            });
        }
        Ok(nested)
    }
}

/// One submodule on its way into the worktree.
struct One<'a> {
    checkouts: &'a Checkouts<'a>,
    submodule: &'a Planned,
    display: &'a str,
    dir: PathBuf,
}

impl One<'_> {
    fn too_slow(&self, source: Option<Box<StepCause>>) -> MoveError {
        MoveError::Step {
            step: "submodule".to_owned(),
            detail: Some(format!(
                "Checking out submodule {} took too long. Check network speed or repository access on this machine, then move again.",
                self.display
            )),
            source,
        }
    }

    fn unavailable(&self, source: Option<Box<StepCause>>) -> MoveError {
        MoveError::Step {
            step: "submodule".to_owned(),
            detail: Some(format!(
                "Submodule {} at commit {} could not be checked out here. Push the submodule commits and check repository access on this machine, then move again.",
                self.display,
                short(&self.submodule.commit)
            )),
            source,
        }
    }

    /// Runs a command within what is left of the shared time.
    async fn timed(&self, command: GitCommand) -> Result<(), MoveError> {
        let left = self
            .checkouts
            .deadline
            .saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(self.too_slow(None));
        }
        match self.checkouts.run.run(command.timeout(left)).await {
            Ok(_) => Ok(()),
            Err(MoveError::Step { source, .. }) => Err(
                if matches!(
                    source.as_deref(),
                    Some(StepCause::Git(VcsError::Timeout { .. }))
                ) {
                    self.too_slow(source)
                } else {
                    self.unavailable(source)
                },
            ),
            Err(error) => Err(error),
        }
    }

    fn network_env(&self, hooks: &HookSwitches, more: &[(&str, &str)]) -> EnvChanges {
        let base = NETWORK_ENV
            .map(|(name, value)| (name.into(), Some(value.into())))
            .to_vec();
        let config: Vec<(&str, &str)> = [("protocol.ext.allow", "never")]
            .into_iter()
            .chain(more.iter().copied())
            .collect();
        hooks.env(self.checkouts.run, base, &config)
    }

    /// Clones without a checkout and without the user's template, which can hold hooks.
    async fn clone_unchecked(
        &self,
        parent: &Path,
        git_dir: &Path,
        hooks: &HookSwitches,
    ) -> Result<(), MoveError> {
        if let Some(folder) = git_dir.parent() {
            tokio::fs::create_dir_all(folder)
                .await
                .map_err(|error| self.unavailable(Some(Box::new(error.into()))))?;
        }
        let config = [
            ("init.defaultBranch", PROBE_BRANCH),
            ("init.templateDir", ""),
        ];
        let clone = hookless(
            parent,
            [
                "-c",
                &format!("init.defaultBranch={PROBE_BRANCH}"),
                "clone",
                "--quiet",
                "--no-checkout",
                "--template=",
                "--separate-git-dir",
            ],
        )
        .arg(git_dir)
        .args(["--", &self.submodule.url])
        .arg(&self.dir)
        .envs(&self.network_env(hooks, &config));
        self.timed(clone).await?;
        if exists(&self.dir.join(".git")).await {
            Ok(())
        } else {
            Err(self.unavailable(None))
        }
    }

    async fn check_out(&self, hooks: &HookSwitches) -> Result<(), MoveError> {
        let run = self.checkouts.run;
        let env = self.network_env(hooks, &[]);
        let commit = self.submodule.commit.as_str();
        let object = format!("{commit}^{{commit}}");
        let has_commit = ["cat-file", "-e", &object];
        if !run.succeeds(&self.dir, has_commit).await? {
            let fetch = ["fetch", "--quiet", "--no-tags", "origin", commit];
            self.timed(hookless(&self.dir, fetch).envs(&env)).await?;
            if !run.succeeds(&self.dir, has_commit).await? {
                return Err(self.unavailable(None));
            }
        }
        // Before the checkout, whose LFS filter would contact the address in `.lfsconfig`.
        let bytes = lfs::check_submodule(run, &self.dir, commit).await?;
        if let Some(check) = self.checkouts.space {
            let bytes =
                bytes.ok_or_else(|| refused("Could not read the file sizes of a submodule."))?;
            check(self.dir.clone(), bytes).await.map_err(refused)?;
        }
        let checkout = ["checkout", "--quiet", "--detach", "--force", commit];
        self.timed(hookless(&self.dir, checkout).envs(&env)).await
    }

    /// The clone is at the commit, has an index, and shows no change.
    async fn verify(&self) -> Result<(), MoveError> {
        let run = self.checkouts.run;
        let head = run
            .answer(&self.dir, ["rev-parse", "--verify", "HEAD"])
            .await?;
        if head.as_deref() != Some(self.submodule.commit.as_str()) {
            return Err(self.unavailable(None));
        }
        let index = run
            .answer(&self.dir, ["rev-parse", "--git-path", "index"])
            .await?
            .filter(|index| !index.is_empty());
        let has_index = match index {
            Some(index) => exists(&paths::resolve(&self.dir, index)).await,
            None => false,
        };
        if !has_index {
            return Err(self.unavailable(None));
        }
        let flags = ["--ignore-submodules=all", "--untracked-files=no"];
        let status = run.run(status(&self.dir, flags).allow_failure()).await?;
        if status.exit_code != 0 || !status.stdout.is_empty() {
            return Err(self.unavailable(None));
        }
        Ok(())
    }
}

async fn exists(path: &Path) -> bool {
    tokio::fs::try_exists(path).await.unwrap_or(false)
}

/// The hooks that git's config would start in the clone. Config can be included for a git
/// directory or a remote's address, so git is asked in an empty repository in the clone's place.
async fn probe_hooks(
    run: Run<'_>,
    parent: &Parent<'_>,
    git_dir: &Path,
    url: &str,
) -> Result<HookSwitches, MoveError> {
    let failed = |error: io::Error| MoveError::failed("config", error);
    // The outermost folder the probe creates, to remove all of it again.
    let mut created = None;
    for folder in git_dir.ancestors() {
        if folder == parent.git_dir || tokio::fs::try_exists(folder).await.unwrap_or(true) {
            break;
        }
        created = Some(folder.to_path_buf());
    }
    let probe = command(parent.dir, ["--git-dir"])
        .arg(git_dir)
        .args(["-c", &format!("remote.origin.url={url}")]);
    let hooks = parent.hooks.clone();
    let Some(created) = created else {
        return hooks.and(run, probe).await;
    };
    let read = async {
        for folder in ["objects", "refs"] {
            tokio::fs::create_dir_all(git_dir.join(folder))
                .await
                .map_err(failed)?;
        }
        let head = format!("ref: refs/heads/{PROBE_BRANCH}\n");
        tokio::fs::write(git_dir.join("HEAD"), head)
            .await
            .map_err(failed)?;
        hooks.and(run, probe).await
    }
    .await;
    if let Err(error) = tokio::fs::remove_dir_all(&created).await {
        tracing::warn!(%error, "could not remove the probe for a submodule's hooks");
    }
    read
}

/// The entry itself, not what a link points at; `None` when there is none.
fn entry(path: &Path) -> Result<Option<std::fs::FileType>, MoveError> {
    match std::fs::symlink_metadata(path) {
        Ok(info) => Ok(Some(info.file_type())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(MoveError::failed("submodule", error)),
    }
}

/// Git's own guards for a submodule's checkout and git directory, applied before anything is
/// written: no link on the way to either, nothing in the checkout yet, and no git directory
/// that is, or lies in, another submodule's.
fn refuse_unsafe_paths(
    parent: &Path,
    parent_git_dir: &Path,
    submodule: &Planned,
    display: &str,
) -> Result<(), MoveError> {
    let failed = |error: io::Error| MoveError::failed("submodule", error);
    let is_below = |outer: &Path, inner: &Path| -> Result<bool, MoveError> {
        let outer = dunce::canonicalize(outer).map_err(failed)?;
        let inner = dunce::canonicalize(inner).map_err(failed)?;
        Ok(inner != outer && inner.starts_with(outer))
    };

    let mut checkout = Some(parent.to_path_buf());
    for segment in submodule.path.split('/') {
        let Some(at) = checkout.as_mut() else {
            break;
        };
        at.push(segment);
        match entry(at)? {
            None => checkout = None,
            Some(kind) if !kind.is_dir() => {
                return Err(refused(format!(
                    "Submodule {display} has an unsafe checkout path."
                )));
            }
            Some(_) => {}
        }
    }
    if let Some(checkout) = checkout {
        if !is_below(parent, &checkout)? {
            return Err(refused(format!(
                "Submodule {display} resolves outside the worktree."
            )));
        }
        let mut entries = std::fs::read_dir(&checkout).map_err(failed)?;
        if entries.next().is_some() {
            return Err(refused(format!(
                "Submodule {display} checkout directory is not empty."
            )));
        }
    }

    let mut at = parent_git_dir.join("modules");
    let mut segments = submodule.name.split('/').peekable();
    let mut is_modules_folder = true;
    loop {
        match entry(&at)? {
            None => return Ok(()),
            Some(kind) if !kind.is_dir() => {
                return Err(refused(format!(
                    "Submodule {display} has an unsafe Git metadata path."
                )));
            }
            Some(_) => {}
        }
        if segments.peek().is_none() {
            return Err(refused(format!(
                "Submodule {display} metadata path overlaps another submodule."
            )));
        }
        // By a git directory's content, so that names like `deps/objects` and `deps/library`
        // can sit side by side.
        if !is_modules_folder && is_git_dir(&at)? {
            return Err(refused(format!(
                "Submodule {display} metadata path sits inside another submodule's Git directory."
            )));
        }
        if !is_below(parent_git_dir, &at)? {
            return Err(refused(format!(
                "Submodule {display} metadata path resolves outside the Git directory."
            )));
        }
        is_modules_folder = false;
        at.extend(segments.next());
    }
}

fn is_git_dir(path: &Path) -> Result<bool, MoveError> {
    let is_file = |name: &str| Ok(entry(&path.join(name))?.is_some_and(|kind| kind.is_file()));
    let is_folder = |name: &str| Ok(entry(&path.join(name))?.is_some_and(|kind| kind.is_dir()));
    Ok(
        is_file("HEAD")?
            && (is_file("commondir")? || (is_folder("objects")? && is_folder("refs")?)),
    )
}
