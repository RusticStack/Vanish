//! Copies the ignored files that `.worktreeinclude` names into a new worktree, as Claude Code and
//! Codex do: gitignore patterns, read from the checkout the worktree is made from.
//!
//! As in Claude Code, a pattern reaches into a folder that is ignored as a whole only when it
//! names that folder. `.env` therefore never walks `node_modules`.

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use tokio_util::sync::CancellationToken;

use crate::git::{Git, GitCommand, split_nul};

const FILE_NAME: &str = ".worktreeinclude";
const LIST_MAX_BYTES: usize = 64 * 1024 * 1024;
const LIST_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const REPORT_INTERVAL: Duration = Duration::from_millis(200);

/// Copies the files from the checkout `source` to `worktree`, telling `progress` how many of
/// how many are done. Returns what is missing there, in words. After a cancel some are missing.
pub(crate) async fn copy(
    git: &Git,
    source: &Path,
    worktree: &Path,
    progress: impl Fn(usize, usize) + Send + 'static,
    cancel: &CancellationToken,
) -> Option<String> {
    let missing = match copy_named(git, source, worktree, progress, cancel).await {
        Ok(missing) => missing.told(),
        Err(why) => Some(format!("Could not copy what {FILE_NAME} names: {why}")),
    };
    let missing = missing.filter(|_| !cancel.is_cancelled());
    if let Some(missing) = &missing {
        tracing::warn!(worktree = %worktree.display(), missing, "a worktree lacks ignored files");
    }
    missing
}

async fn copy_named(
    git: &Git,
    source: &Path,
    worktree: &Path,
    progress: impl Fn(usize, usize) + Send + 'static,
    cancel: &CancellationToken,
) -> Result<Missing, String> {
    let file = source.join(FILE_NAME);
    let patterns = blocking(move || Patterns::read(&file)).await?;
    let Some(patterns) = patterns.map_err(|error| error.to_string())? else {
        return Ok(Missing::default());
    };
    let ignored = GitCommand::new("Worktree.listIgnored", source).args([
        "-c",
        "core.fsmonitor=false",
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
    ]);
    let ignored = run(git, ignored, cancel).await?;
    let (from, to, stop) = (source.to_owned(), worktree.to_owned(), cancel.clone());
    let (named, mut missing) = blocking(move || {
        let (mut named, mut missing) = (BTreeSet::new(), Missing::default());
        for path in split_nul(&ignored, false) {
            match path.strip_suffix('/') {
                Some(folder) => patterns.walk(&from, folder, &mut named, &mut missing, &stop),
                None if patterns.name(path, false) => drop(named.insert(path.to_owned())),
                None => {}
            }
        }
        let mut folders = PlainFolders::default();
        named.retain(|path| {
            if to.join(path).symlink_metadata().is_ok() {
                return false;
            }
            let plain = folders.hold(&from, path) && folders.hold(&to, path);
            if !plain {
                missing.add(path, "it lies behind a link");
            }
            plain
        });
        (named, missing)
    })
    .await?;
    if named.is_empty() {
        return Ok(missing);
    }

    // Git answers with the paths that it ignores and does not track on the worktree's branch, so
    // a secret never shows up there as a new file to commit.
    let paths: Vec<&str> = named.iter().map(String::as_str).collect();
    let allowed = GitCommand::new("Worktree.checkIgnored", worktree)
        .args([
            "-c",
            "core.fsmonitor=false",
            "check-ignore",
            "-z",
            "--stdin",
        ])
        .stdin(paths.join("\0"));
    let allowed = run(git, allowed, cancel).await?;
    let allowed: BTreeSet<String> = split_nul(&allowed, false)
        .into_iter()
        .map(str::to_owned)
        .collect();
    for path in named.difference(&allowed) {
        missing.add(path, "Git does not ignore it on this branch");
    }

    let (from, to, stop) = (source.to_owned(), worktree.to_owned(), cancel.clone());
    blocking(move || {
        let total = allowed.len();
        let mut done = 0;
        progress(done, total);
        let mut told = Instant::now();
        for path in &allowed {
            if stop.is_cancelled() {
                return missing;
            }
            match copy_file(&from.join(path), &to.join(path)) {
                Ok(()) => done += 1,
                Err(error) => missing.add(path, &error.to_string()),
            }
            if told.elapsed() >= REPORT_INTERVAL {
                told = Instant::now();
                progress(done, total);
            }
        }
        progress(done, total);
        missing
    })
    .await
}

async fn run(git: &Git, command: GitCommand, cancel: &CancellationToken) -> Result<String, String> {
    let command = command
        .allow_failure()
        .timeout(LIST_TIMEOUT)
        .max_output(LIST_MAX_BYTES)
        .fail_on_output_limit();
    let output = git.run(command, cancel).await;
    let output = output.map_err(|error| error.detail())?;
    // `check-ignore` ends with 1 when it ignores nothing.
    if matches!(output.exit_code, 0 | 1) {
        Ok(output.stdout)
    } else {
        Err(output.stderr.trim().to_owned())
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())
}

/// `to` does not exist.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let kind = from.symlink_metadata()?;
    if kind.is_symlink() {
        return Err(io::Error::other("it is a link"));
    }
    if !kind.is_file() {
        return Err(io::Error::other("it is no plain file"));
    }
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::copy(from, to).map(drop).inspect_err(|_| {
        // Half a file would look like a whole one.
        let _ = std::fs::remove_file(to);
    })
}

struct Patterns {
    named: Gitignore,
    /// The folders on the way to what is named.
    ways: Gitignore,
}

impl Patterns {
    /// `None` without the file, which is the switch for all of this.
    fn read(file: &Path) -> io::Result<Option<Self>> {
        match file.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
            Ok(metadata) if !metadata.is_file() => {
                return Err(io::Error::other("it is no plain file"));
            }
            Ok(_) => {}
        }
        let text = std::fs::read(file)?;
        let text = String::from_utf8_lossy(&text);
        let lines = || text.trim_start_matches('\u{feff}').lines();
        Ok(Some(Self {
            named: matcher(lines().map(str::to_owned))?,
            ways: matcher(lines().flat_map(folders_on_the_way))?,
        }))
    }

    fn name(&self, path: &str, is_folder: bool) -> bool {
        self.named
            .matched_path_or_any_parents(path, is_folder)
            .is_ignore()
    }

    /// Adds what is named in `folder`, which Git ignores as a whole.
    fn walk(
        &self,
        root: &Path,
        folder: &str,
        named: &mut BTreeSet<String>,
        missing: &mut Missing,
        cancel: &CancellationToken,
    ) {
        if !self.name(folder, true) && !self.ways.matched(folder, true).is_ignore() {
            return;
        }
        let path = root.join(folder);
        if path.symlink_metadata().is_ok_and(|kind| !kind.is_dir()) {
            return missing.add(folder, "it is a link");
        }
        // Another repository, or a worktree whose `.git` file would make the copy a second door
        // to the same index.
        if cancel.is_cancelled() || path.join(".git").symlink_metadata().is_ok() {
            return;
        }
        let entries = std::fs::read_dir(&path).and_then(Iterator::collect::<io::Result<Vec<_>>>);
        let entries = match entries {
            Ok(entries) => entries,
            Err(error) => return missing.add(folder, &error.to_string()),
        };
        for entry in entries {
            let path = format!("{folder}/{}", entry.file_name().to_string_lossy());
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                self.walk(root, &path, named, missing, cancel);
            } else if self.name(&path, false) {
                named.insert(path);
            }
        }
    }
}

fn matcher(lines: impl Iterator<Item = String>) -> io::Result<Gitignore> {
    let mut builder = GitignoreBuilder::new("");
    builder
        .case_insensitive(cfg!(windows))
        .map_err(io::Error::other)?;
    for line in lines {
        builder.add_line(None, &line).map_err(io::Error::other)?;
    }
    builder.build().map_err(io::Error::other)
}

/// For `vendor/**/config.json`: `/vendor/` and `/vendor/**/`.
fn folders_on_the_way(pattern: &str) -> Vec<String> {
    let pattern = pattern.trim_end();
    if pattern.starts_with(['#', '!']) {
        return Vec::new();
    }
    let parts: Vec<&str> = pattern.trim_matches('/').split('/').collect();
    (1..parts.len())
        .map(|end| &parts[..end])
        .filter(|parts| parts.iter().any(|part| *part != "**"))
        .map(|parts| format!("/{}/", parts.join("/")))
        .collect()
}

/// Which folders are no links, and lie behind none.
#[derive(Default)]
struct PlainFolders(HashMap<PathBuf, bool>);

impl PlainFolders {
    /// Whether every folder between `root` and the file `path` is a real one or does not exist.
    fn hold(&mut self, root: &Path, path: &str) -> bool {
        let Some((folder, _)) = path.rsplit_once('/') else {
            return true;
        };
        let full = root.join(folder);
        if let Some(known) = self.0.get(&full) {
            return *known;
        }
        let plain = self.hold(root, folder)
            && match full.symlink_metadata() {
                Ok(metadata) => metadata.is_dir(),
                Err(error) => error.kind() == io::ErrorKind::NotFound,
            };
        self.0.insert(full, plain);
        plain
    }
}

/// What did not arrive: how many, and the first one with its reason.
#[derive(Default)]
struct Missing {
    count: usize,
    first: String,
}

impl Missing {
    fn add(&mut self, path: &str, why: &str) {
        if self.count == 0 {
            self.first = format!("{path}: {why}");
        }
        self.count += 1;
    }

    fn told(self) -> Option<String> {
        let first = self.first.trim_end_matches('.');
        match self.count {
            0 => None,
            1 => Some(format!("Could not copy {first}.")),
            count => Some(format!(
                "Could not copy {count} files that {FILE_NAME} names, first {first}."
            )),
        }
    }
}
