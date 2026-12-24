//! Capture: stage the working tree into a scratch index over a private object store, commit it,
//! publish the objects, then the ref. The user's index, HEAD and refs are never written.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use tokio_util::sync::CancellationToken;

use super::{
    CheckpointRange, Checkpoints, DIFF_MAX_OUTPUT_BYTES, DURABLE_WRITE, HEAD_MARK_TRAILER,
    HEAD_MOVES_SCAN_LIMIT, HeadMove, IDENTITY, INDEX_CONFIG, LONG_PATHS,
    WORKSPACE_FILES_MAX_OUTPUT_BYTES, checkpoint_message, enabled, excluded_pathspecs, head_mark,
    index_cache, index_file, last_config_value, or_else, owned, required_oid, text_path,
};
use crate::error::{OutputStream, StorageStage, VcsError};
use crate::git::{
    CHECKPOINT_CAPTURE_OPERATION as OPERATION, EnvChanges, GitCommand, Lane, chomp, split_nul,
};
use crate::paths::{self, quote_git_path, unquote_git_path};
use crate::repo;

const PREPARE_OPERATION: &str = "GitVcsDriver.checkpoints.prepareCheckpoint";
const PREPARATION_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const RECOVERY_TIMEOUT: Duration = Duration::from_secs(5);
/// How long an unsent prompt may keep preparing.
const PREPARE_BUDGET: Duration = Duration::from_secs(3);
const RECOVERY_MAX_CANDIDATES: usize = 64;
const FLAGGED_ENTRIES_MAX_BYTES: usize = 1024 * 1024;

/// What to snapshot.
#[derive(Debug, Clone, Default)]
pub struct CaptureInput {
    pub cwd: PathBuf,
    pub checkpoint_ref: String,
    /// The checkpoint this one follows, so a turn that switched branches starts where it landed.
    pub previous_checkpoint_ref: Option<String>,
    /// Folders below `cwd` (relative, `/`-separated) that other checkpoints own.
    pub exclude_paths: Vec<String>,
}

/// Work left when staging timed out: hashing the files into the object store ahead of the next
/// capture, without writing a checkpoint. Run it with [`Checkpoints::prepare_objects`].
#[derive(Debug, Clone)]
pub struct PrepareObjects {
    input: CaptureInput,
    common_dir: String,
}

/// One disposable index made ready ahead of a capture: HEAD's entries and a stat cache.
pub(super) struct Prepared {
    cwd: PathBuf,
    index_path: PathBuf,
    head: String,
    config: String,
    checksum: [u8; 32],
    index_time: u64,
    bytes: Vec<u8>,
}

struct CaptureRepository {
    common_dir: String,
    index_path: Option<String>,
    top_level: Option<String>,
    prefix: String,
    head_exists: bool,
    head: Option<String>,
}

/// Why one attempt did not produce a result.
enum Attempt {
    /// The kept index no longer matches what a rebuilt one would stage.
    Stale,
    Failed(VcsError),
}

impl From<VcsError> for Attempt {
    fn from(error: VcsError) -> Self {
        Self::Failed(error)
    }
}

/// What one attempt found.
struct Captured {
    range: Option<CheckpointRange>,
    /// Set when staging timed out, alongside the timeout error.
    prepare: Option<PrepareObjects>,
}

struct Scratch<'a> {
    cwd: &'a Path,
    index: PathBuf,
    env: EnvChanges,
    private_objects: PathBuf,
    shared_objects: PathBuf,
}

impl Scratch<'_> {
    /// A command on the scratch index and private objects.
    fn git(&self, args: &[&str]) -> GitCommand {
        GitCommand::new(OPERATION, self.cwd)
            .args(args)
            .envs(&self.env)
    }

    fn indexed(&self, args: &[&str]) -> GitCommand {
        GitCommand::new(OPERATION, self.cwd)
            .args(INDEX_CONFIG)
            .args(args)
            .envs(&self.env)
    }
}

fn unique_id() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    format!("{:016x}", hasher.finish())
}

/// Seconds since the epoch of `path`'s modification time, after shifting it by `millis`, with the
/// milliseconds rounded as Node's `Date` does.
pub(super) async fn mtime_seconds(path: &Path, millis: i128) -> Option<i64> {
    let modified = tokio::fs::metadata(path).await.ok()?.modified().ok()?;
    let nanos = match modified.duration_since(UNIX_EPOCH) {
        Ok(after) => i128::try_from(after.as_nanos()).ok()?,
        Err(before) => -i128::try_from(before.duration().as_nanos()).ok()?,
    };
    let rounded = (nanos + 500_000).div_euclid(1_000_000);
    i64::try_from((rounded + millis).div_euclid(1000)).ok()
}

pub(super) async fn set_mtime(path: &Path, seconds: u64) -> std::io::Result<()> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        std::fs::File::options().write(true).open(path)?.set_times(
            std::fs::FileTimes::new()
                .set_accessed(time)
                .set_modified(time),
        )
    })
    .await?
}

/// Below the source's timestamp even if it was rounded up, preserving Git's racy check.
async fn racy_time(path: &Path) -> Option<u64> {
    u64::try_from(mtime_seconds(path, -1).await?)
        .ok()
        .filter(|&seconds| seconds > 0)
}

fn storage(cwd: &Path, stage: StorageStage, source: std::io::Error) -> VcsError {
    VcsError::CheckpointStorage {
        operation: OPERATION,
        cwd: text_path(cwd),
        stage,
        source,
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> std::io::Result<T> {
    tokio::task::spawn_blocking(work).await?
}

impl Checkpoints {
    /// Snapshots the working tree into `input.checkpoint_ref`, and returns the range from
    /// `previous_checkpoint_ref`, or `None` when there is none to compare with.
    ///
    /// # Errors
    /// If git fails, the directory is ignored by its repository, or the objects cannot be
    /// published. When staging times out, `on_staging_timeout` receives the work to run later.
    pub async fn capture(
        &self,
        input: CaptureInput,
        on_staging_timeout: Option<&mut (dyn FnMut(PrepareObjects) + Send)>,
    ) -> Result<Option<CheckpointRange>, VcsError> {
        let this = self.clone();
        let (result, prepare) = owned(move |cancel| async move {
            let mut prepare = None;
            let result = this.capture_task(input, &mut prepare, &cancel).await;
            Ok((result, prepare))
        })
        .await?;
        if let (Some(job), Some(callback)) = (prepare, on_staging_timeout) {
            callback(job);
        }
        result
    }

    /// Hashes the files a timed-out capture could not stage in time.
    ///
    /// # Errors
    /// As [`Checkpoints::capture`].
    pub async fn prepare_objects(&self, job: PrepareObjects) -> Result<(), VcsError> {
        let this = self.clone();
        owned(move |cancel| async move {
            let mut prepare = None;
            match this
                .capture_once(
                    &job.input,
                    false,
                    Some(&job.common_dir),
                    &mut prepare,
                    &cancel,
                )
                .await
            {
                Ok(_) => Ok(()),
                Err(Attempt::Failed(error)) => Err(error),
                // Preparing claims no kept index, so none can be stale.
                Err(Attempt::Stale) => Err(VcsError::Cancelled),
            }
        })
        .await
    }

    pub(super) fn capture_task<'a>(
        &'a self,
        input: CaptureInput,
        prepare: &'a mut Option<PrepareObjects>,
        cancel: &'a CancellationToken,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<Option<CheckpointRange>, VcsError>> + Send + 'a>,
    > {
        Box::pin(async move {
            // A kept index that turns out stale costs one more capture, rebuilt as before.
            let captured = match self
                .capture_once(&input, false, None, prepare, cancel)
                .await
            {
                Err(Attempt::Stale) => self.capture_once(&input, true, None, prepare, cancel).await,
                other => other,
            };
            match captured {
                Ok(captured) => {
                    if captured.prepare.is_some() {
                        *prepare = captured.prepare;
                    }
                    Ok(captured.range)
                }
                Err(Attempt::Failed(error)) => Err(error),
                // Without a kept index nothing can be stale.
                Err(Attempt::Stale) => Err(VcsError::Cancelled),
            }
        })
    }

    async fn resolve_capture_repository(
        &self,
        cwd: &Path,
        operation: &'static str,
        cancel: &CancellationToken,
    ) -> Result<CaptureRepository, VcsError> {
        // --verify prints HEAD after the paths; --quiet leaves only paths for an unborn HEAD.
        let command = GitCommand::new(operation, cwd)
            .args([
                "rev-parse",
                "--path-format=absolute",
                "--git-common-dir",
                "--git-path",
                "index",
                "--show-toplevel",
                "--show-prefix",
                "--verify",
                "--quiet",
                "HEAD",
            ])
            .allow_failure();
        let output = self.run(command, cancel).await?;
        let head_exists = output.exit_code == 0;
        let head_checked = head_exists || output.exit_code == 1;
        let lines: Vec<&str> = output.stdout.split('\n').collect();
        if head_checked
            && lines.len() == if head_exists { 6 } else { 5 }
            && lines.last() == Some(&"")
        {
            return Ok(CaptureRepository {
                common_dir: lines[0].to_owned(),
                index_path: Some(lines[1].to_owned()),
                top_level: Some(lines[2].to_owned()),
                prefix: lines[3].to_owned(),
                head_exists,
                head: head_exists.then(|| lines[4].to_owned()),
            });
        }
        // Git before 2.31 echoes --path-format, and a path containing a newline spans lines.
        // Separate commands read the paths as before and report a failure the same way.
        let common = GitCommand::new("GitVcsDriver.checkpoints.resolveGitCommonDir", cwd)
            .args(["rev-parse", "--git-common-dir"]);
        let common = self.run(common, cancel).await?;
        let common = chomp(&common.stdout);
        let common_dir = if Path::new(common).is_absolute() {
            common.to_owned()
        } else {
            // Git reports relative paths from the physical directory, not a symlink to it.
            text_path(&paths::resolve(paths::real_path(cwd).await, common))
        };
        let prefix = GitCommand::new(operation, cwd).args(["rev-parse", "--show-prefix"]);
        let prefix = self.run(prefix, cancel).await?;
        let head_exists = if head_checked {
            head_exists
        } else {
            let command = GitCommand::new("GitVcsDriver.checkpoints.hasHeadCommit", cwd)
                .args(["rev-parse", "--verify", "HEAD"])
                .allow_failure();
            self.run(command, cancel).await?.exit_code == 0
        };
        Ok(CaptureRepository {
            common_dir,
            index_path: None,
            top_level: None,
            prefix: chomp(&prefix.stdout).to_owned(),
            head_exists,
            head: None,
        })
    }

    /// One read for sparse checkout and the config deciding the blobs of unchanged files.
    pub(super) async fn read_capture_config(
        &self,
        cwd: &Path,
        operation: &'static str,
        cancel: &CancellationToken,
    ) -> Result<crate::git::GitOutput, VcsError> {
        let command = GitCommand::new(operation, cwd)
            .args([
                "config",
                "--null",
                "--get-regexp",
                r"^(core\.(sparsecheckout|autocrlf|eol|filemode|symlinks|ignorecase|precomposeunicode|checkstat|trustctime|ignorestat|attributesfile|checkroundtripencoding)|filter\..*)$",
            ])
            .allow_failure();
        self.run(command, cancel).await
    }

    /// Prepares an index for the next capture of `cwd`, without touching the working tree. Never
    /// fails (a capture simply does the work itself), does nothing while another preparation
    /// runs, and gives up after three seconds.
    pub async fn prepare(&self, cwd: &Path) {
        let Ok(_one_at_a_time) = self.state.preparing.try_acquire() else {
            return;
        };
        let this = Self {
            lane: Lane::CheckpointPreparation,
            ..self.clone()
        };
        let cwd = cwd.to_path_buf();
        let work = owned(move |cancel| async move { this.prepare_task(&cwd, &cancel).await });
        let _ = tokio::time::timeout(PREPARE_BUDGET, work).await;
    }

    async fn prepare_task(&self, cwd: &Path, cancel: &CancellationToken) -> Result<(), VcsError> {
        let repository = self
            .resolve_capture_repository(cwd, PREPARE_OPERATION, cancel)
            .await?;
        let (Some(head), Some(index_path)) = (repository.head, repository.index_path) else {
            return Ok(());
        };
        if !repository.prefix.is_empty() {
            return Ok(());
        }
        let index_path = PathBuf::from(index_path);
        let Ok(metadata) = tokio::fs::metadata(&index_path).await else {
            return Ok(());
        };
        if metadata.len() < 44 || metadata.len() > index_file::MAX_BYTES {
            return Ok(());
        }
        let Some(index_time) = racy_time(&index_path).await else {
            return Ok(());
        };
        let config = self
            .read_capture_config(cwd, PREPARE_OPERATION, cancel)
            .await?;
        if config.exit_code > 1
            || last_config_value(&config.stdout, "core.sparsecheckout").is_some()
        {
            return Ok(());
        }
        // Even a Git index rewrite can run a hook or inspect racy files. Keep it away from the
        // working tree and never fetch missing objects on behalf of an unsent prompt.
        // TMPDIR can be inside the project and be staged by a concurrent capture.
        let Ok(directory) = tempfile::Builder::new()
            .prefix("vanish-checkpoint-prep-")
            .tempdir_in(&repository.common_dir)
        else {
            return Ok(());
        };
        let work_tree = directory.path().join("worktree");
        let scratch = directory.path().join("index");
        if tokio::fs::create_dir(&work_tree).await.is_err() {
            return Ok(());
        }
        let Ok(contents) = tokio::fs::read(&index_path).await else {
            return Ok(());
        };
        if contents.len() as u64 != metadata.len()
            || tokio::fs::write(&scratch, contents).await.is_err()
        {
            return Ok(());
        }
        let Some(checksum) = index_cache::checksum(&scratch).await else {
            return Ok(());
        };
        // Git 2.54 can run configured hooks independently of hooksPath. Only `git config` honors
        // GIT_CONFIG, so clear it to see the same settings as read-tree.
        let hooks = GitCommand::new(PREPARE_OPERATION, cwd)
            .args(["config", "--name-only", "--get-regexp", r"^hook\."])
            .env_remove("GIT_CONFIG")
            .allow_failure();
        let hooks = self.run(hooks, cancel).await?;
        if hooks.exit_code != 1 || !hooks.stdout.is_empty() {
            return Ok(());
        }
        let mut args: Vec<OsString> = INDEX_CONFIG.iter().map(OsString::from).collect();
        args.push("-c".into());
        let mut hooks_path = OsString::from("core.hooksPath=");
        hooks_path.push(&work_tree);
        args.push(hooks_path);
        args.extend(["-c".into(), "hook.post-index-change.enabled=false".into()]);
        let env: EnvChanges = vec![
            ("GIT_INDEX_FILE".into(), Some(scratch.clone().into())),
            ("GIT_WORK_TREE".into(), Some(work_tree.into())),
            ("GIT_NO_LAZY_FETCH".into(), Some("1".into())),
            ("GIT_ALLOW_PROTOCOL".into(), Some("".into())),
        ];
        let read_tree = GitCommand::new(PREPARE_OPERATION, cwd)
            .args(&args)
            .args(["read-tree", "--reset", &head])
            .envs(&env);
        self.run(read_tree, cancel).await?;
        let Ok(bytes) = tokio::fs::read(&scratch).await else {
            return Ok(());
        };
        if bytes.len() as u64 > index_file::MAX_BYTES {
            return Ok(());
        }
        match index_file::has_flagged_entries(&bytes) {
            Some(true) => return Ok(()),
            Some(false) => {}
            None => {
                let command = GitCommand::new(PREPARE_OPERATION, cwd)
                    .args(&args)
                    .args(["ls-files", "-v", "-z"])
                    .envs(&env);
                if self.scan_index_flags(command, cancel).await? {
                    return Ok(());
                }
            }
        }
        *self
            .state
            .prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(Prepared {
            cwd: cwd.to_path_buf(),
            index_path,
            head,
            config: config.stdout,
            checksum,
            index_time,
            bytes,
        }));
        Ok(())
    }

    /// One attempt. `preparing` names the common directory when only objects are wanted.
    async fn capture_once(
        &self,
        input: &CaptureInput,
        rebuild_index: bool,
        preparing: Option<&str>,
        prepare: &mut Option<PrepareObjects>,
        cancel: &CancellationToken,
    ) -> Result<Captured, Attempt> {
        let none = || Captured {
            range: None,
            prepare: None,
        };
        let cwd = input.cwd.as_path();
        // git add rejects a pathspec naming an ignored folder, and skips that folder anyway.
        let exclusions = if input.exclude_paths.is_empty() {
            Vec::new()
        } else {
            excluded_pathspecs(
                &repo::filter_ignored_paths(&self.state.git, cwd, &input.exclude_paths, cancel)
                    .await?,
            )
        };
        let repository = self
            .resolve_capture_repository(cwd, OPERATION, cancel)
            .await?;
        if preparing.is_some_and(|common| common != repository.common_dir) {
            return Ok(none());
        }
        // Read the reflog alongside the rest, but finish before staging so a branch switch during
        // staging still belongs to the next checkpoint.
        let (config, workspace_ignored, moves) = tokio::join!(
            self.read_capture_config(cwd, OPERATION, cancel),
            self.is_workspace_ignored(cwd, &repository.prefix, cancel),
            async {
                if preparing.is_some() || repository.head.is_none() {
                    Ok(Vec::new())
                } else {
                    self.read_head_moves(cwd, cancel).await
                }
            },
        );
        let (config, workspace_ignored, moves) = (config?, workspace_ignored?, moves?);

        let common_dir = PathBuf::from(&repository.common_dir);
        let temp_index = paths::join(
            &common_dir,
            format!("vanish-checkpoint-index-{}", unique_id()),
        );
        // VcsProcess clears inherited object selectors, so every other command uses this store.
        let shared_objects = paths::join(&common_dir, "objects");
        // Isolate bulk-checkin packs so cleanup cannot remove another Git writer's objects.
        let private = {
            let shared = shared_objects.clone();
            blocking(move || {
                tempfile::Builder::new()
                    .prefix("tmp_objdir-vanish-checkpoint-")
                    .tempdir_in(shared)
            })
            .await
            .map_err(|source| storage(cwd, StorageStage::Isolate, source))?
        };
        let private_objects = private.path().to_path_buf();
        // git-lfs's clean filter copies each file into <lfs.storage>/tmp while hashing it and
        // strands that copy when killed. Give it storage removed with the private objects.
        let private_lfs = paths::join(&private_objects, "lfs");
        let quoted = quote_git_path(&text_path(&shared_objects));
        // Git accepts C-quoted alternate paths, including path-list separators.
        let alternates = if quoted.starts_with('"') {
            quoted
        } else {
            format!("\"{quoted}\"")
        };
        let mut env: EnvChanges = vec![
            ("GIT_INDEX_FILE".into(), Some(temp_index.clone().into())),
            (
                "GIT_OBJECT_DIRECTORY".into(),
                Some(private_objects.clone().into()),
            ),
            // A filter must not publish refs that depend on our disposable store.
            (
                "GIT_QUARANTINE_PATH".into(),
                Some(private_objects.clone().into()),
            ),
            (
                "GIT_ALTERNATE_OBJECT_DIRECTORIES".into(),
                Some(alternates.into()),
            ),
        ];
        env.extend(
            IDENTITY
                .iter()
                .map(|(name, value)| (OsString::from(name), Some(OsString::from(value)))),
        );
        // Any command on the scratch index can run the clean filter, not just add.
        env.extend(
            self.state
                .git
                .config_env(&[], &[("lfs.storage", private_lfs.as_os_str())]),
        );
        let scratch = Scratch {
            cwd,
            index: temp_index,
            env,
            private_objects,
            shared_objects,
        };

        let attempt = self
            .stage_and_publish(
                input,
                &repository,
                &scratch,
                Staging {
                    config: &config,
                    workspace_ignored,
                    moves,
                    exclusions,
                    rebuild_index,
                    preparing: preparing.is_some(),
                },
                prepare,
                cancel,
            )
            .await;

        let index = text_path(&scratch.index);
        for file in [
            index.clone(),
            format!("{index}.lock"),
            format!("{index}.keep"),
        ] {
            let _ = tokio::fs::remove_file(file).await;
        }
        let range = match attempt {
            Ok(range) => range,
            Err(error) => {
                remove_private(private).await;
                return Err(error);
            }
        };
        if preparing.is_none() {
            // The tree records only each submodule's HEAD, so submodules keep their own ref.
            let has_submodules = match &repository.top_level {
                Some(top) => tokio::fs::try_exists(paths::join(top, ".gitmodules"))
                    .await
                    .unwrap_or(true),
                None => true,
            };
            if has_submodules {
                self.capture_submodules(input, cancel).await?;
            }
        }
        remove_private(private).await;
        Ok(Captured {
            range,
            prepare: None,
        })
    }

    /// A submodule that cannot be captured drops its ref, so restore leaves it alone.
    async fn capture_submodules(
        &self,
        input: &CaptureInput,
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        let submodules = match self.list_submodules(&input.cwd, cancel).await {
            Ok(submodules) => submodules,
            Err(VcsError::Cancelled) => return Err(VcsError::Cancelled),
            Err(error) => {
                tracing::warn!(cwd = %input.cwd.display(), %error, "submodule checkpoint capture failed");
                return Ok(());
            }
        };
        for cwd in submodules {
            let child = CaptureInput {
                cwd: cwd.clone(),
                checkpoint_ref: input.checkpoint_ref.clone(),
                ..CaptureInput::default()
            };
            let mut ignored = None;
            match self.capture_task(child, &mut ignored, cancel).await {
                Ok(_) => {}
                Err(VcsError::Cancelled) => return Err(VcsError::Cancelled),
                Err(error) => {
                    tracing::warn!(cwd = %cwd.display(), %error, "submodule checkpoint capture failed");
                    let refs = [input.checkpoint_ref.clone()];
                    or_else(self.delete_task(&cwd, &refs, cancel).await, ())?;
                }
            }
        }
        Ok(())
    }
}

async fn remove_private(private: tempfile::TempDir) {
    let path = private.keep();
    if let Err(error) = tokio::fs::remove_dir_all(&path).await {
        tracing::warn!(%error, "Could not remove private checkpoint objects");
    }
}

struct Staging<'a> {
    config: &'a crate::git::GitOutput,
    workspace_ignored: bool,
    moves: Vec<HeadMove>,
    exclusions: Vec<String>,
    rebuild_index: bool,
    preparing: bool,
}

struct Previous {
    commit: String,
    tree: String,
    captured_at: String,
    head: String,
    message: String,
}

struct TurnStart {
    commit: String,
    tree: String,
    landed_on: String,
}

impl Checkpoints {
    async fn stage_and_publish(
        &self,
        input: &CaptureInput,
        repository: &CaptureRepository,
        scratch: &Scratch<'_>,
        staging: Staging<'_>,
        prepare: &mut Option<PrepareObjects>,
        cancel: &CancellationToken,
    ) -> Result<Option<CheckpointRange>, Attempt> {
        let cwd = scratch.cwd;
        let config = &staging.config.stdout;
        let mut sparse = enabled(config, "core.sparsecheckout");
        if sparse {
            let command = GitCommand::new(OPERATION, cwd)
                .args(["add", "-h"])
                .allow_failure();
            let help = self.run(command, cancel).await?;
            sparse = [&help.stdout, &help.stderr]
                .iter()
                .any(|text| text.contains("--sparse") || text.contains("--[no-]sparse"));
        }
        let capture_index = match &repository.top_level {
            Some(top_level)
                if !staging.preparing
                    && repository.head.is_some()
                    && !sparse
                    && !staging.workspace_ignored =>
            {
                let location = index_cache::Location::new(
                    Path::new(&repository.common_dir),
                    &input.checkpoint_ref,
                    cwd,
                );
                let fingerprint = self
                    .fingerprint(
                        cwd,
                        &format!("{}\0{config}", staging.config.exit_code),
                        Path::new(&repository.common_dir),
                        Path::new(top_level),
                        &repository.prefix,
                        cancel,
                    )
                    .await?;
                Some((location, fingerprint, top_level.as_str()))
            }
            _ => None,
        };
        let claimed = match (&capture_index, &repository.head) {
            (Some((location, fingerprint, top_level)), Some(head)) if !staging.rebuild_index => {
                let claim = index_cache::Claim {
                    location,
                    fingerprint,
                    top_level: Path::new(top_level),
                    prefix: &repository.prefix,
                    exclude_paths: &input.exclude_paths,
                    head,
                    index_file: &scratch.index,
                    env: &scratch.env,
                };
                self.claim_index(claim, cancel).await?
            }
            _ => None,
        };
        let previous_tree = claimed.as_ref().map(|claimed| claimed.tree.clone());
        if repository.head_exists && previous_tree.is_none() {
            let reused = self
                .reuse_user_index(
                    repository,
                    scratch,
                    config,
                    sparse,
                    capture_index.is_some() && !staging.rebuild_index,
                    cancel,
                )
                .await;
            if !or_else(reused, false)? {
                if sparse {
                    let command = GitCommand::new(OPERATION, cwd)
                        .args(["config", "--bool", "core.sparseCheckoutCone"])
                        .allow_failure();
                    // Rebuilding a non-cone index loses exclusions; do not publish false deletions.
                    if self.run(command, cancel).await?.stdout.trim() != "true" {
                        return Err(VcsError::exit(
                            OPERATION,
                            "git read-tree",
                            cwd,
                            1,
                            "Cannot rebuild a checkpoint index for non-cone sparse checkout.",
                        )
                        .into());
                    }
                }
                let index = text_path(&scratch.index);
                for file in [index.clone(), format!("{index}.lock")] {
                    let _ = tokio::fs::remove_file(file).await;
                }
                let read_tree = if sparse {
                    scratch.indexed(&["-c", "index.sparse=true", "read-tree", "--reset", "HEAD"])
                } else {
                    scratch.indexed(&["read-tree", "HEAD"])
                };
                self.run(read_tree, cancel).await?;
            }
        }

        let ignore_case = enabled(config, "core.ignorecase");
        let needs_additions = if staging.workspace_ignored {
            true
        } else {
            let in_process = self
                .staged_additions_in_process(
                    repository,
                    scratch,
                    previous_tree.is_some(),
                    ignore_case,
                )
                .await;
            match in_process {
                Some(needed) => needed,
                // Git answers for an index this process cannot compare. Usually nothing is staged
                // that HEAD lacks, and listing a large repository's ignored paths costs ten times
                // as much.
                None => {
                    let command = GitCommand::new(OPERATION, cwd)
                        .args(staged_diff_args("A", &input.exclude_paths))
                        .env("GIT_OPTIONAL_LOCKS", "0")
                        .max_output(1);
                    let staged = self.run(command, cancel).await;
                    or_else(staged.map(|out| !out.stdout.is_empty()), true)?
                }
            }
        };
        if needs_additions {
            self.seed_staged_additions(
                input,
                scratch,
                staging.workspace_ignored,
                ignore_case,
                cancel,
            )
            .await?;
        }
        if staging.workspace_ignored {
            let command = scratch
                .indexed(&["ls-files", "--cached", "-z", "--", "."])
                .max_output(1);
            if self.run(command, cancel).await?.stdout.is_empty() {
                return Err(VcsError::Unsupported {
                    operation: OPERATION,
                    detail: "The workspace directory is ignored by its Git repository.".to_owned(),
                }
                .into());
            }
        }

        let mark = head_mark(&staging.moves, repository.head.as_deref());

        let staged = self
            .stage_files(scratch, &staging, sparse, &[], false, cancel)
            .await;
        match staged {
            Ok(()) => {}
            Err(error @ VcsError::Timeout { .. }) => {
                if !staging.preparing {
                    *prepare = Some(PrepareObjects {
                        input: CaptureInput {
                            previous_checkpoint_ref: None,
                            ..input.clone()
                        },
                        common_dir: repository.common_dir.clone(),
                    });
                }
                return Err(error.into());
            }
            Err(error @ VcsError::Exit { .. }) => {
                // Recovery keeps indexed versions of unreadable files, which must be HEAD's.
                if previous_tree.is_some() {
                    return Err(Attempt::Stale);
                }
                let limit = if staging.preparing {
                    PREPARATION_TIMEOUT
                } else {
                    RECOVERY_TIMEOUT
                };
                let recovery = self.recover_staging(scratch, &staging, sparse, cancel);
                // Past the limit, the dropped child is killed by its guard.
                match tokio::time::timeout(limit, recovery).await {
                    Ok(recovered) => {
                        if !recovered? {
                            return Err(error.into());
                        }
                    }
                    Err(_) => return Err(error.into()),
                }
            }
            Err(error) => return Err(error.into()),
        }

        // Files can change while preparing. Only a capture at a turn boundary may write a tree, a
        // kept index or a ref.
        if staging.preparing {
            publish_objects(scratch).await?;
            return Ok(None);
        }

        // A claim can repair entries and add always rescans the workspace. Only the exact index
        // that wrote the saved tree can still use it, including after those repairs.
        let unchanged_index = match &claimed {
            Some(index_cache::Claimed {
                tree,
                checksum: Some(checksum),
            }) => (index_cache::checksum(&scratch.index)
                .await
                .is_some_and(|current| index_cache::hex(&current) == *checksum))
            .then(|| tree.clone()),
            _ => None,
        };
        let tree = match unchanged_index {
            Some(tree) => tree,
            None => {
                let command = scratch.indexed(DURABLE_WRITE).arg("write-tree");
                let output = self.run(command, cancel).await?;
                required_oid(&output, "git write-tree", "tree", cwd)?
            }
        };
        // Git converts a file whose stat is unchanged by the rules it was first hashed under.
        if let Some(previous_tree) = &previous_tree
            && *previous_tree != tree
        {
            let command = scratch
                .git(&["diff-tree", "-r", "-z", "--name-only", "--no-renames"])
                .args([
                    previous_tree.as_str(),
                    &tree,
                    "--",
                    ":(top,glob)**/.gitattributes",
                ])
                .max_output(1);
            if !self.run(command, cancel).await?.stdout.is_empty() {
                return Err(Attempt::Stale);
            }
        }
        // Hard-linked now: the branch-switch start below rewrites the scratch index.
        let kept_index = PathBuf::from(format!("{}.keep", text_path(&scratch.index)));
        let kept = capture_index.is_some()
            && tokio::fs::hard_link(&scratch.index, &kept_index)
                .await
                .is_ok();

        // Read once: it is both where a branch switch is replayed from and the turn's range.
        let previous = match &input.previous_checkpoint_ref {
            Some(previous) => self.read_previous(cwd, previous, cancel).await?,
            None => None,
        };

        // Switching branches rewrites files the turn never wrote, and only HEAD's reflog tells a
        // switch from a reset. The trailer marks where that reflog stood for the next checkpoint.
        let turn_start = match (&mark, &previous) {
            (Some(_), Some(previous)) => {
                let start = self
                    .turn_start(input, scratch, previous, &staging.moves, cancel)
                    .await;
                match start {
                    Ok(start) => start,
                    Err(VcsError::Cancelled) => return Err(VcsError::Cancelled.into()),
                    Err(error) => {
                        tracing::warn!(cwd = %cwd.display(), %error, "checkpoint branch switch turn start failed");
                        None
                    }
                }
            }
            _ => None,
        };

        let message = checkpoint_message(&input.checkpoint_ref, mark.as_deref());
        // Git before 2.31 leaves `head` unread; a range names the parent the commit got.
        let parent_head = if !repository.head_exists || repository.head.is_some() {
            repository.head.clone().unwrap_or_default()
        } else if previous.is_none() {
            String::new()
        } else {
            self.resolve_head(cwd, cancel).await?.unwrap_or_default()
        };
        // HEAD is the first parent so authored paths can see how HEAD moved between checkpoints.
        let mut commit_tree = scratch.git(DURABLE_WRITE).args(["commit-tree", &tree]);
        if repository.head_exists {
            commit_tree = commit_tree.args([
                "-p",
                if parent_head.is_empty() {
                    "HEAD"
                } else {
                    &parent_head
                },
            ]);
        }
        if let Some(start) = &turn_start {
            commit_tree = commit_tree.args(["-p", &start.commit]);
        }
        let output = self.run(commit_tree.args(["-m", &message]), cancel).await?;
        let commit = required_oid(&output, "git commit-tree", "commit", cwd)?;

        self.publish_lfs_objects(scratch, Path::new(&repository.common_dir), cancel)
            .await?;
        publish_objects(scratch).await?;

        let update = GitCommand::new(OPERATION, cwd).args(DURABLE_WRITE).args([
            "update-ref",
            &input.checkpoint_ref,
            &commit,
        ]);
        self.run(update, cancel).await?;
        if let Some((location, fingerprint, _)) = &capture_index
            && kept
        {
            self.save_index(location, &kept_index, &tree, fingerprint)
                .await;
        }
        Ok(previous.map(|previous| {
            // A turn start is committed at the previous checkpoint's time, after `landed_on`.
            let unchanged = tree
                == *turn_start
                    .as_ref()
                    .map_or(&previous.tree, |start| &start.tree);
            CheckpointRange {
                from: turn_start
                    .as_ref()
                    .map_or(previous.commit, |start| start.commit.clone()),
                to: commit,
                from_captured_at: previous.captured_at,
                start_head: turn_start.map_or(previous.head, |start| start.landed_on),
                end_head: parent_head,
                unchanged,
            }
        }))
    }

    /// Starts the scratch index from the user's, so files it already knows are not rehashed.
    /// False to rebuild from HEAD instead.
    async fn reuse_user_index(
        &self,
        repository: &CaptureRepository,
        scratch: &Scratch<'_>,
        config: &str,
        sparse: bool,
        may_use_prepared: bool,
        cancel: &CancellationToken,
    ) -> Result<bool, VcsError> {
        let cwd = scratch.cwd;
        let user_index = match &repository.index_path {
            Some(path) => PathBuf::from(path),
            None => {
                let command = GitCommand::new(OPERATION, cwd).args([
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-path",
                    "index",
                ]);
                PathBuf::from(self.run(command, cancel).await?.stdout.trim())
            }
        };
        let Some(index_time) = racy_time(&user_index).await else {
            return Ok(false);
        };
        let ready = self
            .state
            .prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(ready) = ready
            && ready.cwd == cwd
            && ready.index_path == user_index
            && Some(ready.head.as_str()) == repository.head.as_deref()
            && ready.config == config
            && may_use_prepared
            && Some(ready.checksum) == index_cache::checksum(&user_index).await
        {
            let written = tokio::fs::write(&scratch.index, &ready.bytes).await;
            let timed = match written {
                Ok(()) => set_mtime(&scratch.index, index_time.min(ready.index_time)).await,
                Err(error) => Err(error),
            };
            return Ok(timed.is_ok());
        }
        if tokio::fs::copy(&user_index, &scratch.index).await.is_err() {
            return Ok(false);
        }
        self.run(scratch.indexed(&["read-tree", "--reset", "HEAD"]), cancel)
            .await?;
        // read-tree can rewrite the index, so restore its racy timestamp afterward.
        if set_mtime(&scratch.index, index_time).await.is_err() {
            return Ok(false);
        }
        if !sparse && Self::read_index_flags(&scratch.index).await == Some(false) {
            return Ok(true);
        }
        // Manually flagged entries hide edits from add -A, so they are re-added below with no
        // stat cache. Every other entry keeps its stat data and is not rehashed.
        let mut records = FlaggedRecords::new(sparse);
        let listing = scratch
            .indexed(&["ls-files", "--full-name", "--sparse", "--stage", "-v", "-z"])
            .max_output(4096);
        self.git()
            .run_streaming(
                listing,
                &mut |stream, chunk| {
                    if stream == OutputStream::Stdout {
                        records.push(chunk);
                    }
                },
                cancel,
            )
            .await?;
        if records.fallback {
            return Ok(false);
        }
        let FlaggedRecords {
            mut flagged,
            skipped,
            ..
        } = records;
        if !skipped.is_empty() {
            let paths: Vec<&str> = skipped
                .iter()
                .map(|entry| {
                    entry
                        .split_once('\t')
                        .map_or(entry.as_str(), |(_, path)| path)
                })
                .collect();
            let stdin: String = paths.iter().map(|path| format!("{path}\0")).collect();
            // check-rules echoes a subset of its input, so the input size bounds its output.
            let rules = scratch
                .indexed(&["sparse-checkout", "check-rules", "-z"])
                .max_output(stdin.len())
                .fail_on_output_limit()
                .stdin(stdin);
            let rules = self.run(rules, cancel).await?;
            let selected: HashSet<&str> = rules.stdout.split('\0').collect();
            for (entry, path) in skipped.iter().zip(&paths) {
                if selected.contains(path) {
                    flagged.push(entry.clone());
                }
            }
        }
        if !flagged.is_empty() {
            // Flagged gitlinks keep the fresh-index behaviour rather than a guessed one.
            if flagged.iter().any(|entry| entry.starts_with("160000 ")) {
                return Ok(false);
            }
            let stdin: String = flagged.iter().map(|entry| format!("{entry}\0")).collect();
            let update = scratch
                .indexed(&["update-index", "-z", "--index-info"])
                .stdin(stdin);
            self.run(update, cancel).await?;
            if set_mtime(&scratch.index, index_time).await.is_err() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the user's index stages paths the scratch index lacks. `None` when only Git can
    /// tell.
    async fn staged_additions_in_process(
        &self,
        repository: &CaptureRepository,
        scratch: &Scratch<'_>,
        claimed: bool,
        ignore_case: bool,
    ) -> Option<bool> {
        let user_index = match &repository.index_path {
            Some(path) => PathBuf::from(path),
            None => self.direct_index_path(scratch.cwd).await?,
        };
        let size = match tokio::fs::metadata(&user_index).await {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == ErrorKind::NotFound => return Some(false),
            Err(_) => return None,
        };
        if size > index_file::MAX_DIFF_BYTES {
            return None;
        }
        let user = tokio::fs::read(&user_index).await.ok()?;
        let comparison = index_file::Comparison {
            prefix: &repository.prefix,
            ignore_case,
            ignore_paths: None,
        };
        if !repository.head_exists && !claimed {
            return index_file::has_additional_entries(&user, None, &comparison);
        }
        if tokio::fs::metadata(&scratch.index).await.ok()?.len() > index_file::MAX_DIFF_BYTES {
            return None;
        }
        let base = tokio::fs::read(&scratch.index).await.ok()?;
        index_file::has_additional_entries(&user, Some(&base), &comparison)
    }

    /// Hands every complete line of a command's stdout to `line`.
    async fn stream_lines(
        &self,
        command: GitCommand,
        line: &mut (dyn FnMut(&str) + Send),
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        // core.quotePath keeps listings ASCII, so a chunk boundary cannot split a character.
        let mut pending: Vec<u8> = Vec::new();
        self.git()
            .run_streaming(
                command.max_output(1),
                &mut |stream, chunk| {
                    if stream != OutputStream::Stdout {
                        return;
                    }
                    for piece in chunk.split_inclusive(|&b| b == b'\n') {
                        match piece.strip_suffix(b"\n") {
                            Some(end) => {
                                pending.extend_from_slice(end);
                                line(&String::from_utf8_lossy(&pending));
                                pending.clear();
                            }
                            None => pending.extend_from_slice(piece),
                        }
                    }
                },
                cancel,
            )
            .await?;
        line(&String::from_utf8_lossy(&pending));
        Ok(())
    }

    /// HEAD omits staged-only paths. Seed this workspace's additions: only ignored ones outside
    /// ignored workspaces, so case-only renames do not collide and sparse indexes stay collapsed.
    async fn seed_staged_additions(
        &self,
        input: &CaptureInput,
        scratch: &Scratch<'_>,
        workspace_ignored: bool,
        ignore_case: bool,
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        let cwd = scratch.cwd;
        let mut ignored: Option<HashSet<String>> = None;
        if !workspace_ignored {
            // Lists committed ignored paths too, so it streams rather than buffering.
            let mut paths = HashSet::new();
            let command = GitCommand::new(OPERATION, cwd)
                .args([
                    "-c",
                    "core.quotePath=true",
                    "ls-files",
                    "--cached",
                    "--ignored",
                    "--exclude-standard",
                    "--full-name",
                    "--",
                    ".",
                ])
                .args(excluded_pathspecs(&input.exclude_paths))
                .env("GIT_OPTIONAL_LOCKS", "0");
            self.stream_lines(
                command,
                &mut |line| {
                    if !line.is_empty() {
                        paths.insert(line.to_owned());
                    }
                },
                cancel,
            )
            .await?;
            if paths.is_empty() {
                return Ok(());
            }
            ignored = Some(paths);
        }
        let mut seed = Additions::new(ignored, ignore_case);
        let command = GitCommand::new(OPERATION, cwd)
            .args(staged_diff_args(
                if ignore_case { "AD" } else { "A" },
                &input.exclude_paths,
            ))
            .env("GIT_OPTIONAL_LOCKS", "0");
        if seed.ignored.is_none() {
            let command = command
                .max_output(WORKSPACE_FILES_MAX_OUTPUT_BYTES)
                .fail_on_output_limit();
            let diff = self.run(command, cancel).await?;
            diff.stdout.split('\n').for_each(|line| seed.collect(line));
        } else {
            // Stream so a large import of ordinary files is never buffered.
            self.stream_lines(command, &mut |line| seed.collect(line), cancel)
                .await?;
        }
        let Some(updates) = seed.index_info() else {
            return Ok(());
        };
        // Restore the scratch index's mtime after update-index so Git's racy check stays intact.
        let index_time = mtime_seconds(&scratch.index, 0).await.unwrap_or(0);
        // Git's quoted paths round-trip through index-info, including non-UTF-8 names.
        let update = scratch
            .indexed(&["-c", "index.sparse=false", "update-index", "--index-info"])
            .stdin(updates);
        self.run(update, cancel).await?;
        if let Ok(time) = u64::try_from(index_time)
            && time > 0
        {
            let _ = set_mtime(&scratch.index, time).await;
        }
        Ok(())
    }

    async fn stage_files(
        &self,
        scratch: &Scratch<'_>,
        staging: &Staging<'_>,
        sparse: bool,
        extra: &[String],
        ignore_errors: bool,
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        let mut command = scratch
            .indexed(DURABLE_WRITE)
            .args(LONG_PATHS)
            // safecrlf=true refuses LF files under CRLF conversion; capture them as Git's default.
            .args(["-c", "core.safecrlf=false", "add"]);
        // Unreadable files keep their indexed version and unreadable new files are left out.
        if ignore_errors {
            command = command.arg("--ignore-errors");
        }
        if sparse {
            command = command.arg("--sparse");
        }
        command = command
            // add -A rejects ignored directories even when they contain tracked files.
            .args([
                if staging.workspace_ignored {
                    "-u"
                } else {
                    "-A"
                },
                "--",
                ".",
            ])
            .args(&staging.exclusions)
            .args(extra);
        if staging.preparing {
            command = command.timeout(PREPARATION_TIMEOUT);
        }
        match self.run(command, cancel).await {
            Ok(_) => Ok(()),
            // With --ignore-errors, exit 1 only reports the files it skipped.
            Err(VcsError::Exit { exit_code: 1, .. }) if ignore_errors => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Git cannot stage uncommitted embedded repositories; look for them only after staging
    /// fails. False when there is nothing to try, so the staging error stands.
    async fn recover_staging(
        &self,
        scratch: &Scratch<'_>,
        staging: &Staging<'_>,
        sparse: bool,
        cancel: &CancellationToken,
    ) -> Result<bool, VcsError> {
        let cwd = scratch.cwd;
        let command = GitCommand::new(OPERATION, cwd)
            .args(LONG_PATHS)
            .args([
                "ls-files",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
                ".",
            ])
            .envs(&scratch.env)
            .max_output(WORKSPACE_FILES_MAX_OUTPUT_BYTES);
        let untracked = self.run(command, cancel).await?;
        if untracked.stdout_truncated {
            return Ok(false);
        }
        let candidates: Vec<&str> = split_nul(&untracked.stdout, false)
            .into_iter()
            .filter(|entry| entry.ends_with('/'))
            .collect();
        if candidates.len() > RECOVERY_MAX_CANDIDATES {
            return Ok(false);
        }
        let mut extra = Vec::new();
        for entry in candidates {
            let nested = paths::join(cwd, entry);
            match tokio::fs::try_exists(paths::join(&nested, ".git")).await {
                Err(_) => return Ok(false),
                Ok(false) => continue,
                Ok(true) => {}
            }
            let mut head = GitCommand::new("GitVcsDriver.checkpoints.hasHeadCommit", &nested)
                .args(["rev-parse", "--verify", "HEAD"])
                .allow_failure();
            for name in [
                "GIT_DIR",
                "GIT_WORK_TREE",
                "GIT_COMMON_DIR",
                "GIT_INDEX_FILE",
                "GIT_OBJECT_DIRECTORY",
                "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                "GIT_QUARANTINE_PATH",
            ] {
                head = head.env_remove(name);
            }
            if self.run(head, cancel).await?.exit_code != 0 {
                extra.push(format!(":(exclude,literal){entry}"));
            }
        }
        self.stage_files(scratch, staging, sparse, &extra, true, cancel)
            .await?;
        Ok(true)
    }

    async fn read_previous(
        &self,
        cwd: &Path,
        previous: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<Previous>, VcsError> {
        let command = GitCommand::new(OPERATION, cwd)
            .args(["-c", "log.showSignature=false", "log", "--no-walk"])
            .arg("--format=%H %T %ct %P%n%B")
            .arg(format!("{previous}^{{commit}}"))
            .allow_failure();
        let output = match self.run(command, cancel).await {
            Ok(output) => output,
            Err(VcsError::Cancelled) => return Err(VcsError::Cancelled),
            Err(error) => {
                tracing::warn!(cwd = %cwd.display(), %error, "previous checkpoint lookup failed");
                return Ok(None);
            }
        };
        if output.exit_code != 0 {
            return Ok(None);
        }
        let mut fields = output.stdout.split('\n').next().unwrap_or("").split(' ');
        let commit = fields.next().unwrap_or("").to_owned();
        let tree = fields.next().unwrap_or("").to_owned();
        let captured_at = fields.next().unwrap_or("").to_owned();
        let head = fields.next().unwrap_or("").to_owned();
        Ok(
            (!commit.is_empty() && !tree.is_empty()).then_some(Previous {
                commit,
                tree,
                captured_at,
                head,
                message: output.stdout,
            }),
        )
    }

    /// The previous checkpoint with the branch switches since it applied, which is where this turn
    /// started.
    async fn turn_start(
        &self,
        input: &CaptureInput,
        scratch: &Scratch<'_>,
        previous: &Previous,
        moves: &[HeadMove],
        cancel: &CancellationToken,
    ) -> Result<Option<TurnStart>, VcsError> {
        let Some((marked_at, marked_count)) = parse_mark(&previous.message) else {
            return Ok(None);
        };
        let Some(oldest) = moves.iter().rposition(|m| m.at == marked_at) else {
            return Ok(None);
        };
        // The scan may have ended inside the marked second, so the count cannot be placed.
        if oldest == HEAD_MOVES_SCAN_LIMIT - 1 {
            return Ok(None);
        }
        let Some(since) = (oldest + 1).checked_sub(marked_count) else {
            return Ok(None);
        };
        if moves.get(since).map(|m| m.to.as_str()) != Some(previous.head.as_str()) {
            return Ok(None);
        }
        let switches: Vec<(&str, &str)> = (0..since)
            .rev()
            .filter_map(|index| {
                let moved = &moves[index];
                let from = moves.get(index + 1)?.to.as_str();
                (moved.reason.starts_with("checkout: moving from ") && from != moved.to)
                    .then_some((from, moved.to.as_str()))
            })
            .collect();
        let Some(&(_, landed_on)) = switches.last() else {
            return Ok(None);
        };

        let read_tree = scratch.indexed(&["-c", "index.sparse=false", "read-tree", &previous.tree]);
        self.run(read_tree, cancel).await?;
        for (from, to) in &switches {
            let diff = GitCommand::new(OPERATION, scratch.cwd)
                .args([
                    "-c",
                    "core.quotePath=true",
                    "diff-tree",
                    "-r",
                    "--no-renames",
                ])
                .args([from, to])
                .max_output(DIFF_MAX_OUTPUT_BYTES)
                .fail_on_output_limit();
            let changes = self.run(diff, cancel).await?;
            // A switch succeeds only where the files it replaces were unmodified, so each changed
            // path takes the destination's version. Mode 000000 drops the path.
            let entries: String = changes
                .stdout
                .split('\n')
                .filter_map(switch_entry)
                .map(|entry| entry + "\n")
                .collect();
            if entries.is_empty() {
                continue;
            }
            let update = scratch
                .indexed(&["-c", "index.sparse=false", "update-index", "--index-info"])
                .stdin(entries);
            self.run(update, cancel).await?;
        }
        let write = scratch.indexed(DURABLE_WRITE).arg("write-tree");
        let tree = self.run(write, cancel).await?.stdout.trim().to_owned();
        if tree.is_empty() || tree == previous.tree {
            return Ok(None);
        }
        let commit = scratch
            .git(DURABLE_WRITE)
            .args([
                "commit-tree",
                &tree,
                "-p",
                landed_on,
                "-p",
                &previous.commit,
                "-m",
            ])
            .arg(format!(
                "vanish checkpoint turn start ref={}",
                input.checkpoint_ref
            ))
            // Authored paths read commits newer than the start as the turn's own.
            .env(
                "GIT_COMMITTER_DATE",
                format!("{} +0000", previous.captured_at),
            );
        let commit = self.run(commit, cancel).await?.stdout.trim().to_owned();
        Ok((!commit.is_empty()).then(|| TurnStart {
            commit,
            tree,
            landed_on: landed_on.to_owned(),
        }))
    }

    async fn publish_lfs_objects(
        &self,
        scratch: &Scratch<'_>,
        common_dir: &Path,
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        let cwd = scratch.cwd;
        let fail = |source| storage(cwd, StorageStage::Publish, source);
        let source = scratch.private_objects.join("lfs").join("objects");
        let listed = source.clone();
        let objects = blocking(move || list_lfs_objects(&listed))
            .await
            .map_err(fail)?;
        if objects.is_empty() {
            return Ok(());
        }
        let command = GitCommand::new(OPERATION, cwd)
            .args(["config", "--null", "--get", "lfs.storage"])
            .allow_failure();
        let configured = self.run(command, cancel).await?;
        // git-lfs reads config with -z and uses the value verbatim, spaces and tabs included. It
        // resolves a relative lfs.storage against the common Git directory.
        let configured = configured.stdout.split('\0').next().unwrap_or("");
        let target = paths::resolve(
            common_dir,
            if configured.is_empty() {
                "lfs"
            } else {
                configured
            },
        );
        blocking(move || {
            for entry in objects {
                let from = source.join(&entry);
                let to = target.join("objects").join(&entry);
                if to.try_exists()? {
                    continue;
                }
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                // Identical oids are interchangeable, so losing a race to another writer is fine.
                // lfs.storage may be on another volume, where only a copy can move the object.
                if let Err(cause) = std::fs::rename(&from, &to) {
                    if to.try_exists()? {
                        continue;
                    }
                    let mut partial = to.clone().into_os_string();
                    partial.push(format!(".{}", unique_id()));
                    let copied =
                        std::fs::copy(&from, &partial).and_then(|_| std::fs::rename(&partial, &to));
                    let _ = std::fs::remove_file(&partial);
                    if copied.is_err() {
                        return Err(cause);
                    }
                }
            }
            Ok(())
        })
        .await
        .map_err(fail)
    }
}

/// `xx/yy/<64 hex>` below `root`.
fn list_lfs_objects(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    fn hex(name: &std::ffi::OsStr, length: usize) -> bool {
        name.len() == length
            && name
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    }
    let mut found = Vec::new();
    let first = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        // Absent when no file went through the filter.
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(error),
    };
    for first in first {
        let first = first?;
        if !hex(&first.file_name(), 2) || !first.file_type()?.is_dir() {
            continue;
        }
        for second in std::fs::read_dir(first.path())? {
            let second = second?;
            if !hex(&second.file_name(), 2) || !second.file_type()?.is_dir() {
                continue;
            }
            for object in std::fs::read_dir(second.path())? {
                let object = object?;
                if hex(&object.file_name(), 64) {
                    found.push(
                        Path::new(&first.file_name())
                            .join(second.file_name())
                            .join(object.file_name()),
                    );
                }
            }
        }
    }
    Ok(found)
}

/// Moves the private objects into the shared store. Git's writers have exited.
async fn publish_objects(scratch: &Scratch<'_>) -> Result<(), VcsError> {
    let private = scratch.private_objects.clone();
    let shared = scratch.shared_objects.clone();
    blocking(move || publish_objects_blocking(&private, &shared))
        .await
        .map_err(|source| storage(scratch.cwd, StorageStage::Publish, source))
}

fn publish_objects_blocking(private: &Path, shared: &Path) -> std::io::Result<()> {
    let is_hex = |name: &str| name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    for directory in std::fs::read_dir(private)? {
        let directory = directory?;
        let name = directory.file_name();
        let Some(name) = name.to_str() else { continue };
        let pack = name == "pack";
        if !pack && !(name.len() == 2 && is_hex(name)) {
            continue;
        }
        let source = directory.path();
        let destination = shared.join(name);
        // Most fanouts already exist; mkdir still handles the race.
        if !destination.try_exists()? {
            match std::fs::create_dir(&destination) {
                // Git has already applied core.sharedRepository to the source. Setting the mode
                // bypasses umask, but never changes a pre-existing bucket.
                Ok(()) => {
                    #[cfg(unix)]
                    std::fs::set_permissions(
                        &destination,
                        std::fs::metadata(&source)?.permissions(),
                    )?;
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        let names: HashSet<String> = std::fs::read_dir(&source)?
            .filter_map(|entry| entry.map(|e| e.file_name().into_string().ok()).transpose())
            .collect::<std::io::Result<_>>()?;
        let link = |name: &str| -> std::io::Result<()> {
            let from = source.join(name);
            let to = destination.join(name);
            match std::fs::hard_link(&from, &to) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
                Err(error) if error.kind() == ErrorKind::NotFound => Err(error),
                // Git also falls back to rename without hard links; identical object names are
                // interchangeable.
                Err(_) if to.try_exists()? => Ok(()),
                Err(_) => std::fs::rename(&from, &to),
            }
        };
        if !pack {
            for name in &names {
                if (name.len() == 38 || name.len() == 62) && is_hex(name) {
                    link(name)?;
                }
            }
            continue;
        }
        for name in &names {
            let Some(base) = name.strip_suffix(".pack") else {
                continue;
            };
            let Some(id) = base.strip_prefix("pack-") else {
                continue;
            };
            if !(id.len() == 40 || id.len() == 64)
                || !is_hex(id)
                || !names.contains(&format!("{base}.idx"))
            {
                continue;
            }
            // Link metadata before the pack so an I/O error cannot strand a large unindexed
            // pack. Never roll back shared links: a concurrent writer may depend on them.
            for extension in [".keep", ".promisor", ".rev", ".idx", ".pack"] {
                let file = format!("{base}{extension}");
                if names.contains(&file) {
                    link(&file)?;
                }
            }
        }
    }
    Ok(())
}

fn parse_mark(message: &str) -> Option<(&str, usize)> {
    message.lines().find_map(|line| {
        let value = line.strip_prefix(HEAD_MARK_TRAILER)?.strip_prefix(": ")?;
        let (at, count) = value.split_once(' ')?;
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        if !digits(at) || !digits(count) {
            return None;
        }
        Some((at, count.parse().ok()?))
    })
}

/// An `--index-info` line for one `diff-tree` record; a switch leaves submodule checkouts alone.
fn switch_entry(line: &str) -> Option<String> {
    let (status, path) = line.strip_prefix(':')?.split_once('\t')?;
    let mut fields = status.split(' ');
    let (old_mode, new_mode, _old, new) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    if old_mode == "160000" || new_mode == "160000" {
        return None;
    }
    Some(format!("{new_mode} {new}\t{path}"))
}

fn staged_diff_args(filter: &str, exclude_paths: &[String]) -> Vec<String> {
    let mut args: Vec<String> = [
        "-c",
        "core.quotePath=true",
        // Not --no-relative, which Git before 2.28 rejects.
        "-c",
        "diff.relative=false",
        "diff",
        "--cached",
        "--raw",
        "--no-abbrev",
        "--no-renames",
        "--ignore-submodules=none",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--ita-visible-in-index",
    ]
    .map(str::to_owned)
    .into();
    args.push(format!("--diff-filter={filter}"));
    args.extend(["--".to_owned(), ".".to_owned()]);
    args.extend(excluded_pathspecs(exclude_paths));
    args
}

/// Git's `core.ignorecase` folds ASCII letters only.
fn fold(path: &str) -> String {
    path.to_ascii_lowercase()
}

fn decode_quoted(quoted: &str) -> Option<String> {
    if !quoted.starts_with('"') {
        return Some(quoted.to_owned());
    }
    let decoded = unquote_git_path(quoted);
    (!decoded.contains('\u{FFFD}')).then_some(decoded)
}

struct Entry {
    mode: String,
    oid: String,
    quoted: String,
    decoded: Option<String>,
}

/// Collects the staged paths a scratch index has to be told about.
struct Additions {
    /// The only additions wanted, or every one.
    ignored: Option<HashSet<String>>,
    ignored_folded: Option<HashSet<String>>,
    ignore_case: bool,
    additions: Vec<Entry>,
    deletions: Vec<Entry>,
    raw: Option<Regex>,
}

impl Additions {
    fn new(ignored: Option<HashSet<String>>, ignore_case: bool) -> Self {
        let ignored_folded = match &ignored {
            Some(ignored) if ignore_case => Some(
                ignored
                    .iter()
                    .filter_map(|quoted| decode_quoted(quoted))
                    .map(|path| fold(&path))
                    .collect(),
            ),
            _ => None,
        };
        Self {
            ignored,
            ignored_folded,
            ignore_case,
            additions: Vec::new(),
            deletions: Vec::new(),
            raw: Regex::new(r"^:([0-7]{6}) ([0-7]{6}) ([0-9a-f]+) ([0-9a-f]+) ([AD])\t(.*)$").ok(),
        }
    }

    fn collect(&mut self, line: &str) {
        let Some(found) = self.raw.as_ref().and_then(|raw| raw.captures(line)) else {
            return;
        };
        let (_, [old_mode, new_mode, old, new, status, quoted]) = found.extract();
        if status == "A" && old_mode == "000000" && old.bytes().all(|b| b == b'0') {
            if self
                .ignored
                .as_ref()
                .is_some_and(|ignored| !ignored.contains(quoted))
            {
                return;
            }
            self.additions.push(Entry {
                mode: new_mode.to_owned(),
                oid: new.to_owned(),
                quoted: quoted.to_owned(),
                decoded: decode_quoted(quoted),
            });
            return;
        }
        if !self.ignore_case || status != "D" || new_mode != "000000" {
            return;
        }
        let decoded = decode_quoted(quoted);
        if let Some(folded) = &self.ignored_folded
            && !decoded
                .as_deref()
                .is_some_and(|path| folded.contains(&fold(path)))
        {
            return;
        }
        self.deletions.push(Entry {
            mode: String::new(),
            oid: old.to_owned(),
            quoted: quoted.to_owned(),
            decoded,
        });
    }

    fn index_info(&self) -> Option<String> {
        if self.additions.is_empty() {
            return None;
        }
        let mut updates = String::new();
        if !self.deletions.is_empty() {
            let seeded: HashSet<String> = self
                .additions
                .iter()
                .filter_map(|entry| entry.decoded.as_deref().map(fold))
                .collect();
            for entry in &self.deletions {
                if entry
                    .decoded
                    .as_deref()
                    .is_some_and(|p| seeded.contains(&fold(p)))
                {
                    updates.push_str(&format!("0 {}\t{}\n", entry.oid, entry.quoted));
                }
            }
        }
        for entry in &self.additions {
            updates.push_str(&format!("{} {}\t{}\n", entry.mode, entry.oid, entry.quoted));
        }
        Some(updates)
    }
}

/// Picks the flagged and skip-worktree records out of `ls-files --stage -v -z`.
struct FlaggedRecords {
    sparse: bool,
    fallback: bool,
    flagged: Vec<String>,
    skipped: Vec<String>,
    flagged_bytes: usize,
    record_start: bool,
    collect: Option<Collect>,
    record: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
enum Collect {
    Flagged,
    Skipped,
}

impl FlaggedRecords {
    fn new(sparse: bool) -> Self {
        Self {
            sparse,
            fallback: false,
            flagged: Vec::new(),
            skipped: Vec::new(),
            flagged_bytes: 0,
            record_start: true,
            collect: None,
            record: Vec::new(),
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        let mut start = 0;
        while start < chunk.len() && !self.fallback {
            let end = chunk[start..]
                .iter()
                .position(|&b| b == 0)
                .map(|at| start + at);
            if self.record_start {
                let tag = chunk[start];
                self.record.clear();
                // Sparse skip-worktree bits are expected; only in-cone ones are manual.
                self.collect = if tag == b'S' && self.sparse {
                    Some(Collect::Skipped)
                } else if tag.is_ascii_lowercase() || tag == b'S' {
                    Some(Collect::Flagged)
                } else {
                    None
                };
                // index-info cannot keep skip-worktree while dropping assume-unchanged.
                if tag == b's' && self.sparse {
                    self.fallback = true;
                }
            }
            if let Some(collect) = self.collect
                && !self.fallback
            {
                let piece = &chunk[start..end.unwrap_or(chunk.len())];
                self.record.extend_from_slice(piece);
                if collect == Collect::Flagged {
                    self.flagged_bytes += piece.len();
                    if self.flagged_bytes > FLAGGED_ENTRIES_MAX_BYTES {
                        self.fallback = true;
                    }
                }
                if end.is_some() && !self.fallback {
                    let full = std::mem::take(&mut self.record);
                    // Sparse directory entries stay collapsed.
                    if collect == Collect::Flagged || full.last() != Some(&b'/') {
                        // Drop the "<tag> " prefix, leaving "<mode> <oid> <stage>\t<path>".
                        match std::str::from_utf8(full.get(2..).unwrap_or_default()) {
                            Ok(entry) if collect == Collect::Flagged => {
                                self.flagged.push(entry.to_owned());
                            }
                            Ok(entry) => self.skipped.push(entry.to_owned()),
                            Err(_) => self.fallback = true,
                        }
                    }
                }
            }
            self.record_start = end.is_some();
            let Some(end) = end else { break };
            start = end + 1;
        }
    }
}
