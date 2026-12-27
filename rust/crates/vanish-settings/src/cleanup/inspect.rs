//! What Git and the disk must say before a checkout may go.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;
use vanish_contracts::WorktreeKeepWhen;
use vanish_git::driver::is_non_repository_stderr;
use vanish_git::{Git, GitCommand, GitOutput, VcsError, unquote_git_path};

use crate::{files, paths};

/// Why something is kept, or why looking failed.
pub type Reason = Option<String>;
pub type Result<T> = std::result::Result<T, String>;

const EXCEEDED: &str = "submodule inspection exceeded the limit";
const UNREADABLE: &str = "submodules could not be inspected";
const LIMIT: usize = 10_000;

pub fn first_line(text: &str) -> String {
    text.trim()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(1000)
        .collect()
}

pub fn git_error(error: &VcsError) -> String {
    match error {
        VcsError::Exit {
            context, detail, ..
        } => format!("{}: {}", context.command, first_line(detail)),
        other => first_line(&other.to_string()),
    }
}

fn io_error(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

pub fn exists(path: &Path) -> Result<bool> {
    match path.try_exists() {
        Ok(found) => Ok(found),
        // A path under a regular file cannot exist.
        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => Ok(false),
        Err(error) => Err(io_error(path, &error)),
    }
}

pub fn real_path(path: &Path) -> Result<PathBuf> {
    files::dunce_canonicalize(path).map_err(|error| io_error(path, &error))
}

/// Whether `checkout` is a linked worktree: its `.git` is a file, or git-annex's symlink to an
/// admin folder that points back.
pub fn is_linked_worktree(checkout: &Path) -> Result<bool> {
    let git = checkout.join(".git");
    let metadata = match std::fs::symlink_metadata(&git) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(io_error(&git, &error)),
    };
    if metadata.is_file() {
        return Ok(true);
    }
    if !metadata.is_symlink() {
        return Ok(false);
    }
    let Ok(admin) = files::dunce_canonicalize(&git) else {
        return Ok(false);
    };
    let Ok(back) = std::fs::read_to_string(admin.join("gitdir")) else {
        return Ok(false);
    };
    let back = admin.join(back.trim());
    let same = |a: Option<&Path>| a.and_then(|a| files::dunce_canonicalize(a).ok());
    Ok(same(back.parent()).is_some_and(|back| same(Some(checkout)) == Some(back)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Head {
    /// On the expected branch with no operation in progress.
    Unchanged,
    /// Another branch, or no repository to read.
    Changed,
    /// A merge, rebase or bisect is not finished.
    Unfinished,
    /// Detached at commits that no branch and no remote has.
    Loose,
    /// The branch's ref is gone.
    Unborn,
}

#[derive(Clone, Copy)]
pub struct Checks<'a> {
    pub git: &'a Git,
    pub cancel: &'a CancellationToken,
}

impl Checks<'_> {
    pub async fn run(&self, command: GitCommand) -> Result<GitOutput> {
        self.git
            .run(command, self.cancel)
            .await
            .map_err(|error| git_error(&error))
    }

    pub async fn output<S: AsRef<OsStr>>(
        &self,
        operation: &'static str,
        cwd: &Path,
        args: impl IntoIterator<Item = S>,
    ) -> Result<GitOutput> {
        self.run(GitCommand::new(operation, cwd).args(args)).await
    }

    /// As [`output`](Self::output), returning a non-zero exit instead of failing.
    pub async fn status<S: AsRef<OsStr>>(
        &self,
        operation: &'static str,
        cwd: &Path,
        args: impl IntoIterator<Item = S>,
    ) -> Result<GitOutput> {
        self.run(GitCommand::new(operation, cwd).args(args).allow_failure())
            .await
    }

    /// Feeds each line of output to `line` until it returns `false`.
    async fn lines(
        &self,
        command: GitCommand,
        mut line: impl FnMut(&str) -> bool + Send,
    ) -> Result<()> {
        let stop = self.cancel.child_token();
        let mut pending = Vec::new();
        let mut done = false;
        let result = {
            let mut feed = |bytes: &[u8]| {
                let text = String::from_utf8_lossy(bytes);
                done = done || !line(text.trim_end_matches('\r'));
                if done {
                    stop.cancel();
                }
            };
            let result = self
                .git
                .run_streaming(
                    command,
                    &mut |stream, chunk| {
                        if format!("{stream}") != "stdout" {
                            return;
                        }
                        let mut rest = chunk;
                        while let Some((line, next)) = rest.split_once(|&b| b == b'\n') {
                            pending.extend_from_slice(line);
                            feed(&pending);
                            pending.clear();
                            rest = next;
                        }
                        pending.extend_from_slice(rest);
                    },
                    &stop,
                )
                .await;
            if !pending.is_empty() {
                feed(&pending);
            }
            result
        };
        match result {
            Ok(_) => Ok(()),
            Err(_) if done => Ok(()),
            Err(error) => Err(git_error(&error)),
        }
    }

    /// What `cwd` has checked out, compared with `branch` when given. A missing folder and a
    /// folder outside any repository count as changed.
    pub async fn head(&self, cwd: &Path, branch: Option<&str>) -> Result<Head> {
        const OPERATIONS: [&str; 5] = [
            "rebase-merge",
            "rebase-apply",
            "MERGE_HEAD",
            "MERGE_AUTOSTASH",
            "BISECT_LOG",
        ];
        // `None` when there is no repository to read.
        let read = async |args: Vec<&str>, allowed: i32| -> Result<Option<GitOutput>> {
            let command = GitCommand::new("StorageCleanup.branchChanged", cwd)
                .args(args)
                .env("LC_ALL", "C")
                .allow_failure();
            let output = match self.run(command).await {
                Ok(output) => output,
                Err(_) if !exists(cwd)? => return Ok(None),
                Err(error) => return Err(error),
            };
            if output.exit_code == 0 || output.exit_code == allowed {
                return Ok(Some(output));
            }
            if is_non_repository_stderr(&output.stderr) {
                return Ok(None);
            }
            let detail = first_line(&output.stderr);
            Err(format!(
                "git: {}",
                if detail.is_empty() {
                    "command failed"
                } else {
                    &detail
                }
            ))
        };
        let mut args = vec!["rev-parse", "--git-path", "index"];
        args.extend(OPERATIONS.iter().flat_map(|name| ["--git-path", name]));
        let Some(paths) = read(args, 0).await? else {
            return Ok(Head::Changed);
        };
        let mut lines = paths.stdout.trim_end().lines();
        let (Some(index), states) = (lines.next(), lines.collect::<Vec<_>>()) else {
            return Ok(Head::Changed);
        };
        if states.len() != OPERATIONS.len() {
            return Ok(Head::Changed);
        }
        if exists(&cwd.join(format!("{index}.lock")))? {
            return Err(
                "git: Git index is locked. Status will resume when the index lock is removed."
                    .to_owned(),
            );
        }
        // Even on a branch, a paused merge can hold edits only in its autostash.
        for state in states {
            if exists(&cwd.join(state))? {
                return Ok(Head::Unfinished);
            }
        }
        let Some(head) = read(vec!["symbolic-ref", "--quiet", "HEAD"], 1).await? else {
            return Ok(Head::Changed);
        };
        // Removal keeps branches but drops a detached HEAD, so only commits held elsewhere are
        // safe.
        if head.exit_code != 0 {
            let args = vec![
                "rev-list",
                "--max-count=1",
                "HEAD",
                "--not",
                "--branches",
                "--remotes",
            ];
            let Some(unreachable) = read(args, 0).await? else {
                return Ok(Head::Changed);
            };
            return Ok(if unreachable.stdout.trim().is_empty() {
                Head::Unchanged
            } else {
                Head::Loose
            });
        }
        let reference = head.stdout.trim();
        let Some(born) = read(vec!["rev-parse", "--verify", "--quiet", reference], 1).await? else {
            return Ok(Head::Changed);
        };
        if born.exit_code != 0 {
            return Ok(Head::Unborn);
        }
        let name = reference.strip_prefix("refs/heads/");
        Ok(if branch.is_some() && name != branch {
            Head::Changed
        } else {
            Head::Unchanged
        })
    }

    /// Files Git status skips (assume-unchanged, skip-worktree) that differ from the index.
    async fn hidden_change(
        &self,
        cwd: &Path,
        mut gitlinks: Option<&mut Vec<(PathBuf, String)>>,
    ) -> Result<Reason> {
        const OP: &str = "StorageCleanup.hiddenTrackedChanges";
        let sparse = self
            .output(
                OP,
                cwd,
                [
                    "config",
                    "--type=bool",
                    "--default=false",
                    "core.sparseCheckout",
                ],
            )
            .await?;
        // Sparse checkouts flag every file outside the cone; Git unflags those it finds on disk.
        let sparse = sparse.stdout.trim() == "true";
        let mut flagged: Vec<(String, String, String)> = Vec::new();
        let mut overflow = None;
        let command = GitCommand::new(OP, cwd)
            .args(["-c", "core.quotePath=false", "ls-files", "-s", "-v"])
            .max_output(64 * 1024)
            .mark_truncation();
        self.lines(command, |line| {
            // "<tag> <mode> <object> <stage>\t<file>"
            let Some((head, file)) = line.split_once('\t') else {
                return true;
            };
            let mut fields = head.split(' ');
            let (Some(tag), Some(mode), Some(id)) = (fields.next(), fields.next(), fields.next())
            else {
                return true;
            };
            if mode == "160000" {
                if let Some(gitlinks) = gitlinks.as_deref_mut() {
                    if gitlinks.len() >= LIMIT {
                        overflow = Some(EXCEEDED);
                    } else {
                        let file = if file.starts_with('"') {
                            unquote_git_path(file)
                        } else {
                            file.to_owned()
                        };
                        gitlinks.push((cwd.to_path_buf(), file));
                    }
                }
                return true;
            }
            let lowercase = tag.len() == 1 && tag.chars().all(|c| c.is_ascii_lowercase());
            if !(lowercase || (!sparse && tag == "S")) {
                return true;
            }
            if flagged.len() < LIMIT {
                flagged.push((mode.to_owned(), id.to_owned(), file.to_owned()));
            } else {
                overflow = Some("hidden tracked files exceed the inspection limit");
            }
            true
        })
        .await?;
        if let Some(overflow) = overflow {
            return Ok(Some(overflow.to_owned()));
        }
        let changed = |file: &str| {
            Ok(Some(format!(
                "has uncommitted changes hidden from git status ({file})"
            )))
        };
        // Such names do not spell the path on disk.
        if let Some((.., file)) = flagged
            .iter()
            .find(|(.., file)| file.starts_with('"') || file.contains('\u{fffd}'))
        {
            return changed(file);
        }
        let mut plain: Vec<(String, String)> = Vec::new();
        // Without core.symlinks a tracked link is a regular file holding its target.
        let mut link_files: Vec<(String, String)> = Vec::new();
        for (mode, id, file) in flagged {
            let path = cwd.join(&file);
            let metadata = match std::fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(io_error(&path, &error)),
            };
            if metadata.is_file() {
                if mode == "120000" {
                    link_files.push((id, file));
                } else {
                    plain.push((id, file));
                }
            } else if metadata.is_symlink() && mode == "120000" {
                // Hashing a link's path would hash the file it points to.
                let target = std::fs::read_link(&path).map_err(|error| io_error(&path, &error))?;
                let command = GitCommand::new(OP, cwd)
                    .args(["hash-object", "--stdin"])
                    .stdin(target.as_os_str().as_encoded_bytes().to_vec());
                if self.run(command).await?.stdout.trim() != id {
                    return changed(&file);
                }
            } else {
                return changed(&file);
            }
        }
        for (entries, flag) in [(plain, None), (link_files, Some("--no-filters"))] {
            if entries.is_empty() {
                continue;
            }
            let input: String = entries
                .iter()
                .map(|(_, file)| format!("{file}\n"))
                .collect();
            let command = GitCommand::new(OP, cwd)
                .arg("hash-object")
                .args(flag)
                .arg("--stdin-paths")
                .max_output(1024 * 1024)
                .stdin(input);
            let output = self.run(command).await?;
            let mut ids = output.stdout.split('\n');
            if let Some((_, file)) = entries.iter().find(|(id, _)| ids.next() != Some(id)) {
                return changed(file);
            }
        }
        Ok(None)
    }

    /// Why the checkout's own files forbid removing it under `keep`. Also collects gitlinks.
    pub async fn local_changes(
        &self,
        cwd: &Path,
        keep: &WorktreeKeepWhen,
        gitlinks: Option<&mut Vec<(PathBuf, String)>>,
    ) -> Result<Reason> {
        self.changes_beside(cwd, &[], keep, gitlinks).await
    }

    /// As [`local_changes`](Self::local_changes), without the folders `apart`, which lie in `cwd`.
    async fn changes_beside(
        &self,
        cwd: &Path,
        apart: &[String],
        keep: &WorktreeKeepWhen,
        gitlinks: Option<&mut Vec<(PathBuf, String)>>,
    ) -> Result<Reason> {
        let tracked_only = *keep == WorktreeKeepWhen::TrackedChanges;
        let untracked = if tracked_only { "no" } else { "normal" };
        let command = GitCommand::new("StorageCleanup.localChanges", cwd)
            .args(["status", "--porcelain=v1", "-z", "--ignore-submodules=none"])
            .arg(format!("--untracked-files={untracked}"))
            .arg("--")
            .args(
                apart
                    .iter()
                    .map(|folder| format!(":(exclude,top,literal){folder}")),
            )
            .max_output(64 * 1024)
            .mark_truncation();
        let status = self.run(command).await?;
        if status.stdout_truncated {
            return Ok(Some("local changes exceed the inspection limit".to_owned()));
        }
        let mut records = status
            .stdout
            .split('\0')
            .filter(|record| !record.is_empty());
        let mut count = 0;
        while let Some(record) = records.next() {
            count += 1;
            // A rename or copy is followed by its old name.
            if record
                .bytes()
                .take(2)
                .any(|state| matches!(state, b'R' | b'C'))
            {
                records.next();
            }
        }
        if count > 0 {
            let files = if count == 1 { "file" } else { "files" };
            return Ok(Some(format!("has uncommitted changes ({count} {files})")));
        }
        let gitlinks = gitlinks.filter(|_| !tracked_only);
        if let Some(hidden) = self.hidden_change(cwd, gitlinks).await? {
            return Ok(Some(hidden));
        }
        if *keep != WorktreeKeepWhen::AnyLocalFiles {
            return Ok(None);
        }
        let command = GitCommand::new("StorageCleanup.ignoredFiles", cwd)
            .args([
                "-c",
                "core.quotePath=false",
                "ls-files",
                "--others",
                "--ignored",
            ])
            .args(["--exclude-standard", "--directory"])
            .max_output(64 * 1024)
            .mark_truncation();
        let mut found = None;
        self.lines(command, |line| {
            let entry = if line.starts_with('"') {
                unquote_git_path(line)
            } else {
                line.to_owned()
            };
            let ignorable =
                entry.is_empty() || entry == "node_modules/" || entry.ends_with("/node_modules/");
            if !ignorable {
                found = Some(entry);
            }
            ignorable
        })
        .await?;
        Ok(found.map(|file| format!("has ignored files ({file})")))
    }

    /// Whether removal needs force for submodules, and why they forbid it. Git cannot remove
    /// them atomically, so everything only they hold is looked at first.
    pub async fn submodules(
        &self,
        cwd: &Path,
        keep: &WorktreeKeepWhen,
        gitlinks: Vec<(PathBuf, String)>,
    ) -> (bool, Reason) {
        self.submodules_checked(cwd, keep, gitlinks)
            .await
            .unwrap_or_else(|_| (false, Some(UNREADABLE.to_owned())))
    }

    /// What goes for good when `cwd` is removed by force. The checkouts `apart` lie in it and are
    /// asked about on their own.
    pub async fn losses(&self, cwd: &Path, apart: &[String]) -> Vec<String> {
        let unread = |error: String| format!("could not be checked ({error})");
        match exists(cwd) {
            Ok(true) => {}
            Ok(false) => return Vec::new(),
            Err(error) => return vec![unread(error)],
        }
        let mut lost = Vec::new();
        match self.head(cwd, None).await {
            Ok(Head::Unchanged | Head::Unborn) => {}
            Ok(Head::Changed) => return vec![unread("not a Git repository".to_owned())],
            Ok(Head::Unfinished) => {
                lost.push("has an unfinished merge, rebase or bisect".to_owned());
            }
            Ok(Head::Loose) => lost.push("has commits that are on no branch".to_owned()),
            Err(error) => return vec![unread(error)],
        }
        let keep = WorktreeKeepWhen::UncommittedChanges;
        let mut gitlinks = Vec::new();
        match self
            .changes_beside(cwd, apart, &keep, Some(&mut gitlinks))
            .await
        {
            Ok(changes) => lost.extend(changes),
            Err(error) => lost.push(unread(error)),
        }
        lost.extend(self.submodules(cwd, &keep, gitlinks).await.1);
        lost
    }

    async fn submodules_checked(
        &self,
        cwd: &Path,
        keep: &WorktreeKeepWhen,
        mut gitlinks: Vec<(PathBuf, String)>,
    ) -> Result<(bool, Reason)> {
        let kept = |reason: &str| Ok((false, Some(reason.to_owned())));
        let inspect = async |args: Vec<&OsStr>| -> Result<Option<String>> {
            let command = GitCommand::new("StorageCleanup.submodules", cwd)
                .args(args)
                .max_output(64 * 1024)
                .mark_truncation();
            let output = self.run(command).await?;
            Ok((!output.stdout_truncated && !output.stderr_truncated).then_some(output.stdout))
        };
        let git_dir = ["rev-parse", "--absolute-git-dir"].map(OsStr::new);
        let Some(admin) = inspect(git_dir.to_vec()).await? else {
            return kept(EXCEEDED);
        };
        let modules = Path::new(admin.trim_end_matches('\n')).join("modules");
        let stored = exists(&modules)?;
        let mut populated: Vec<String> = Vec::new();
        if stored || exists(&cwd.join(".gitmodules"))? {
            let args = [
                "submodule",
                "foreach",
                "--recursive",
                "--quiet",
                "printf \"%s\\0\" \"$toplevel/$sm_path\"",
            ];
            let Some(output) = inspect(args.map(OsStr::new).to_vec()).await? else {
                return kept(EXCEEDED);
            };
            populated = output
                .split('\0')
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect();
        } else if gitlinks.is_empty() {
            return Ok((false, None));
        }
        let mut pending = vec![modules];
        for submodule in &populated {
            let args = ["-C", submodule, "rev-parse", "--absolute-git-dir"];
            let Some(directory) = inspect(args.map(OsStr::new).to_vec()).await? else {
                return kept(EXCEEDED);
            };
            pending.push(PathBuf::from(directory.trim_end_matches('\n')));
        }
        let mut visited = HashSet::new();
        while let Some(directory) = pending.pop() {
            if !exists(&directory)? || !visited.insert(real_path(&directory)?) {
                continue;
            }
            if visited.len() > LIMIT {
                return kept(EXCEEDED);
            }
            if !directory.is_dir() {
                return kept("submodule repository could not be inspected");
            }
            if exists(&directory.join("HEAD"))? {
                let mut args = vec![OsStr::new("--git-dir"), directory.as_os_str()];
                args.extend([OsStr::new("--work-tree"), cwd.as_os_str()]);
                // Checkpoint refs hold workspace snapshots, not commits a user could lose.
                args.extend(
                    [
                        "rev-list",
                        "--max-count=1",
                        "HEAD",
                        "--exclude=refs/vanish/*",
                        // T3 Code may work in the same repositories.
                        "--exclude=refs/t3/*",
                        "--all",
                        "--reflog",
                        "--not",
                        "--remotes",
                    ]
                    .map(OsStr::new),
                );
                let Some(unpushed) = inspect(args).await? else {
                    return kept(EXCEEDED);
                };
                if !unpushed.trim().is_empty() {
                    return kept("submodule has commits not on a remote-tracking ref");
                }
                pending.push(directory.join("modules"));
            } else {
                for entry in read_dir(&directory)? {
                    pending.push(entry);
                }
            }
        }
        // Files are checked after history, to shorten the gap before forced removal.
        for submodule in &populated {
            let path = Path::new(submodule);
            if let Some(changes) = self.local_changes(path, keep, Some(&mut gitlinks)).await? {
                return Ok((false, Some(format!("submodule {changes}"))));
            }
        }
        let force = stored || !populated.is_empty();
        if !gitlinks.is_empty() {
            let root = real_path(cwd)?;
            // Status and foreach omit files in gitlinks never initialized or deinitialized.
            let known: HashSet<PathBuf> = populated
                .iter()
                .map(|path| paths::key(Path::new(path)))
                .collect();
            let mut unchecked = Vec::new();
            for (repository, file) in &gitlinks {
                let base = if repository == cwd { &root } else { repository };
                let submodule = base.join(file);
                if file.contains('\u{fffd}')
                    || file.split('/').any(|part| part == "..")
                    || !paths::inside(&root, &submodule)
                {
                    return kept(UNREADABLE);
                }
                if !known.contains(&paths::key(&submodule)) && exists(&submodule)? {
                    unchecked.push(submodule);
                }
            }
            let mut inspected = unchecked.len();
            while let Some(target) = unchecked.pop() {
                if inspected > LIMIT {
                    return kept(EXCEEDED);
                }
                if paths::key(&real_path(&target)?) != paths::key(&target) || !target.is_dir() {
                    return kept("submodule has local files");
                }
                if target.file_name() == Some(OsStr::new("node_modules")) {
                    continue;
                }
                let entries = read_dir(&target)?;
                inspected += entries.len();
                unchecked.extend(entries);
            }
        }
        Ok((force, None))
    }
}

pub fn read_dir(directory: &Path) -> Result<Vec<PathBuf>> {
    std::fs::read_dir(directory)
        .and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect())
        .map_err(|error| io_error(directory, &error))
}
