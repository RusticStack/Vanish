//! Browsing, listing and searching a workspace.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::blocking;
use crate::collate::{locale_compare, numeric_compare};
use crate::content;
use crate::git::{self, Git};
use crate::index::{Indexes, Item, View};
use crate::paths;
use crate::rank;
use crate::root::{PathOutsideRoot, RootError, normalize_root, resolve_within};
use crate::types::{
    Browse, BrowseEntry, Cancel, ContentCursor, ContentMatches, ContentQuery, Entries, EntryKind,
    IgnoredFile, IgnoredFiles, ProjectEntry, entry,
};

const LIST_MAX_ENTRIES: usize = 25_000;
const IGNORED_FILES_LIMIT: usize = 200;
const IGNORE_CHECK_CHUNK: usize = 1000;
const MIN_FILES_FOR_TRACKED_LOOKUP: usize = 100;
const PATHSPEC_BATCH_CHARS: usize = 16_000;
const GIT_TIMEOUT: Duration = Duration::from_secs(10);
const OUTPUT_MAX: usize = 16 * 1024 * 1024;
const LINK_STAT_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_PENDING_LINK_STATS: usize = 2;

#[derive(Debug, thiserror::Error)]
pub enum BrowseError {
    #[error(
        "Windows-style workspace path '{partial_path}'{} is not supported on '{platform}'.",
        from(cwd)
    )]
    WindowsPathUnsupported {
        partial_path: String,
        cwd: Option<String>,
        platform: &'static str,
    },
    #[error("A current project is required to browse relative workspace path '{partial_path}'.")]
    CurrentProjectRequired { partial_path: String },
    #[error(
        "Failed to read workspace directory '{parent_path}' while browsing '{partial_path}'{}.",
        from(cwd)
    )]
    ReadDirectory {
        parent_path: String,
        partial_path: String,
        cwd: Option<String>,
        #[source]
        source: io::Error,
    },
}

fn from(cwd: &Option<String>) -> String {
    cwd.as_ref()
        .map_or_else(String::new, |cwd| format!(" from '{cwd}'"))
}

#[derive(Debug, thiserror::Error)]
pub enum EntriesError {
    #[error(transparent)]
    Root(#[from] RootError),
    #[error("The search was cancelled.")]
    Cancelled,
    #[error(
        "Failed to read workspace directory '{parent_path}' while browsing '{partial_path}' from '{cwd}'."
    )]
    ReadDirectory {
        cwd: String,
        partial_path: String,
        parent_path: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

static PENDING_LINK_STATS: AtomicUsize = AtomicUsize::new(0);

/// Which links lead to folders. A link to a share that does not answer must not hold
/// up the local folders beside it, and its stuck threads are capped.
fn linked_folders(links: Vec<BrowseEntry>) -> Vec<BrowseEntry> {
    let mut folders = Vec::new();
    for link in links {
        if PENDING_LINK_STATS.load(Ordering::Acquire) >= MAX_PENDING_LINK_STATS {
            continue;
        }
        PENDING_LINK_STATS.fetch_add(1, Ordering::AcqRel);
        let (sender, receiver) = mpsc::channel();
        let path = link.full_path.clone();
        let spawned = std::thread::Builder::new().spawn(move || {
            let is_dir = fs::metadata(path).is_ok_and(|info| info.is_dir());
            PENDING_LINK_STATS.fetch_sub(1, Ordering::AcqRel);
            let _ = sender.send(is_dir);
        });
        if spawned.is_err() {
            PENDING_LINK_STATS.fetch_sub(1, Ordering::AcqRel);
        } else if receiver.recv_timeout(LINK_STAT_TIMEOUT) == Ok(true) {
            folders.push(link);
        }
    }
    folders
}

/// Git uses `cwd/.git` once it holds HEAD, objects and refs; with no `worktrees` or
/// `commondir` there is then no nested worktree. No link is followed to find out.
fn is_plain_main_checkout(cwd: &str) -> bool {
    let git_dir = Path::new(cwd).join(".git");
    let is_dir = |path: &Path| fs::symlink_metadata(path).is_ok_and(|info| info.is_dir());
    let missing = |name: &str| {
        fs::symlink_metadata(git_dir.join(name))
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    };
    let head = git_dir.join("HEAD");
    is_dir(&git_dir)
        && missing("worktrees")
        && missing("commondir")
        && is_dir(&git_dir.join("objects"))
        && is_dir(&git_dir.join("refs"))
        && fs::symlink_metadata(&head).is_ok_and(|info| info.is_file() && info.len() < 512)
        && fs::read(&head).is_ok_and(|bytes| {
            let text = String::from_utf8_lossy(&bytes);
            let text = text.strip_suffix('\n').unwrap_or(&text);
            text.strip_prefix("ref: refs/heads/")
                .is_some_and(|branch| !branch.is_empty() && !branch.contains(['\0', '\n']))
        })
}

fn has_wildcard(path: &str) -> bool {
    path.contains(['*', '?', '[', '\\'])
}

pub struct Workspaces {
    git: Arc<dyn Git>,
    home: String,
    indexes: Indexes,
}

/// Runs `call` on the disk behind `path`, giving up on one that does not answer.
fn on_disk<T: Send + 'static>(
    path: &str,
    call: impl FnOnce() -> T + Send + 'static,
) -> Result<T, EntriesError> {
    blocking::run(path, call).map_err(|source| EntriesError::ReadDirectory {
        cwd: path.to_owned(),
        partial_path: String::new(),
        parent_path: path.to_owned(),
        source: source.into(),
    })
}

impl Workspaces {
    #[must_use]
    pub fn new(git: Arc<dyn Git>, home: impl Into<String>) -> Self {
        Self {
            indexes: Indexes::new(Arc::clone(&git)),
            git,
            home: home.into(),
        }
    }

    fn root(&self, cwd: &str) -> Result<String, EntriesError> {
        let (typed, home) = (cwd.to_owned(), self.home.clone());
        Ok(on_disk(cwd, move || normalize_root(&typed, &home, false))??)
    }

    /// Folders that complete a typed path, anywhere on the host.
    pub fn browse(&self, partial_path: &str, cwd: Option<&str>) -> Result<Browse, BrowseError> {
        let (home, partial, from) = (
            self.home.clone(),
            partial_path.to_owned(),
            cwd.map(str::to_owned),
        );
        let disk = paths::resolve(
            cwd.unwrap_or_default(),
            &paths::expand_home(partial_path, &home),
        );
        blocking::run(&disk, move || browse(&home, &partial, from.as_deref())).unwrap_or_else(
            |source| {
                Err(BrowseError::ReadDirectory {
                    parent_path: disk.clone(),
                    partial_path: partial_path.to_owned(),
                    cwd: cwd.map(str::to_owned),
                    source,
                })
            },
        )
    }

    /// Every file and folder of the workspace, or the children of one folder of it.
    pub fn list(&self, cwd: &str, directory_path: Option<&str>) -> Result<Entries, EntriesError> {
        let root = self.root(cwd)?;
        if let Some(directory_path) = directory_path {
            let (git, root, directory) = (
                Arc::clone(&self.git),
                root.clone(),
                directory_path.to_owned(),
            );
            return on_disk(cwd, move || list_folder(&*git, &root, &directory))?;
        }
        let (view, _) = self.indexes.get(&root, &Cancel::default());
        let mut listing = view.listing.get_or_init(|| whole_listing(&view)).clone();
        listing.truncated |= view.behind;
        Ok(listing)
    }

    /// The ignored files of a workspace, leaving out folders that hold nothing else.
    pub fn list_ignored_files(
        &self,
        cwd: &str,
        query: Option<&str>,
    ) -> Result<IgnoredFiles, EntriesError> {
        let root = self.root(cwd)?;
        let (git, query) = (Arc::clone(&self.git), query.map(str::to_owned));
        on_disk(cwd, move || ignored_files(&*git, &root, query.as_deref()))
    }

    /// Fuzzy search over names. A path relative to a nested worktree is found too.
    pub fn search(
        &self,
        cwd: &str,
        query: &str,
        limit: usize,
        kind: Option<EntryKind>,
        image_only: bool,
    ) -> Result<Entries, EntriesError> {
        let root = self.root(cwd)?;
        let (view, _) = self.indexes.get(&root, &Cancel::default());
        let mut name_query = query.trim();
        // `@`, `/`, `./` and `../` in front of a path say nothing about its name.
        loop {
            let rest = name_query.strip_prefix(['@', '/']).or_else(|| {
                ["..", "."].iter().find_map(|dots| {
                    name_query
                        .strip_prefix(dots)
                        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
                })
            });
            match rest {
                Some(rest) => name_query = rest,
                None => break,
            }
        }
        let mut found = rank::search(&view, name_query, limit, kind, image_only);
        if kind == Some(EntryKind::Directory) || image_only {
            return Ok(found);
        }
        let (git, typed, indexed) = (
            Arc::clone(&self.git),
            query.to_owned(),
            found.entries.clone(),
        );
        let mut entries = on_disk(cwd, move || worktree_files(&*git, &root, &typed, &indexed))?;
        if entries.is_empty() {
            return Ok(found);
        }
        entries.append(&mut found.entries);
        found.truncated |= entries.len() > limit;
        entries.truncate(limit);
        found.entries = entries;
        Ok(found)
    }

    /// A page of matching lines, newest files first. Hand `next` back to go on, and
    /// `cancel` to stop a search nobody waits for.
    pub fn search_contents(
        &self,
        cwd: &str,
        query: &ContentQuery,
        after: Option<&ContentCursor>,
        cancel: &Cancel,
    ) -> Result<(ContentMatches, Option<ContentCursor>), EntriesError> {
        let root = self.root(cwd)?;
        let started = Instant::now();
        let (view, grams) = self.indexes.get(&root, cancel);
        let found = content::search(&root, &view, &grams, query, after, cancel);
        if cancel.is_cancelled() {
            return Err(EntriesError::Cancelled);
        }
        tracing::debug!(elapsed = ?started.elapsed(), "content search");
        Ok(found)
    }

    /// Call after writing files or finishing a turn: the next request reads the disk again.
    pub fn refresh(&self, cwd: &str) {
        let root = self.root(cwd).unwrap_or_else(|_| cwd.to_owned());
        self.indexes.invalidate(&root);
    }
}

/// Folders that complete a typed path, anywhere on the host.
fn browse(home: &str, partial_path: &str, cwd: Option<&str>) -> Result<Browse, BrowseError> {
    if !cfg!(windows)
        && (paths::is_windows_drive_path(partial_path) || partial_path.starts_with(r"\\"))
    {
        return Err(BrowseError::WindowsPathUnsupported {
            partial_path: partial_path.to_owned(),
            cwd: cwd.map(str::to_owned),
            platform: std::env::consts::OS,
        });
    }
    let explicit_relative = matches!(partial_path, "." | "..")
        || ["./", "../", ".\\", "..\\"]
            .iter()
            .any(|prefix| partial_path.starts_with(prefix));
    let read_error = |parent_path: &str, source| BrowseError::ReadDirectory {
        parent_path: parent_path.to_owned(),
        partial_path: partial_path.to_owned(),
        cwd: cwd.map(str::to_owned),
        source,
    };
    let target = if explicit_relative {
        let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
            return Err(BrowseError::CurrentProjectRequired {
                partial_path: partial_path.to_owned(),
            });
        };
        let base =
            paths::absolute(&paths::expand_home(cwd, home)).map_err(|e| read_error(cwd, e))?;
        paths::resolve(&base, partial_path)
    } else {
        paths::absolute(&paths::expand_home(partial_path, home))
            .map_err(|e| read_error(partial_path, e))?
    };
    let whole = partial_path.ends_with(['/', '\\']) || partial_path == "~";
    let (parent_path, prefix) = if whole {
        (target, String::new())
    } else {
        (paths::parent(&target), paths::basename(&target).to_owned())
    };
    let listing = match fs::read_dir(&parent_path) {
        Ok(listing) => Some(listing),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => None,
        Err(error) => return Err(read_error(&parent_path, error)),
    };
    let show_hidden = whole || prefix.starts_with('.');
    let prefix = prefix.to_lowercase();
    let mut entries = Vec::new();
    let mut links = Vec::new();
    for entry in listing.into_iter().flatten() {
        let entry = entry.map_err(|e| read_error(&parent_path, e))?;
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        // A project root is trimmed when added, so a trailing space would add another folder.
        if !(file_type.is_dir() || file_type.is_symlink())
            || !name.to_lowercase().starts_with(&prefix)
            || (!show_hidden && name.starts_with('.'))
            || name.trim_end() != name
        {
            continue;
        }
        let found = BrowseEntry {
            full_path: paths::join(&parent_path, &name),
            name,
        };
        if file_type.is_dir() {
            entries.push(found);
        } else {
            links.push(found);
        }
    }
    entries.extend(linked_folders(links));
    entries.sort_by(|a, b| numeric_compare(&a.name, &b.name));
    Ok(Browse {
        parent_path,
        entries,
    })
}

fn list_folder(git: &dyn Git, root: &str, directory_path: &str) -> Result<Entries, EntriesError> {
    let failed = |source: Box<dyn std::error::Error + Send + Sync>| EntriesError::ReadDirectory {
        cwd: root.to_owned(),
        partial_path: directory_path.to_owned(),
        parent_path: paths::resolve(root, directory_path),
        source,
    };
    let (absolute, relative) = if directory_path.is_empty() {
        (root.to_owned(), String::new())
    } else {
        let resolved = resolve_within(root, directory_path)
            .map_err(|error: PathOutsideRoot| failed(error.into()))?;
        (resolved.absolute, resolved.relative)
    };
    let io = |error: io::Error| failed(error.into());
    let real_root = paths::real_path(root).map_err(io)?;
    // Links may lead out of the root, but not onto a share: Windows would sign in to
    // it with the user's credentials.
    let listable = |real: &str| match paths::relative_within(&real_root, real) {
        Some(below) if paths::is_within_real(&real_root, real) => {
            !below.split('/').any(|segment| segment == ".git")
        }
        _ => !paths::is_network_path(real) && !real.split(['/', '\\']).any(|s| s == ".git"),
    };
    let directory = paths::real_path(&absolute).map_err(io)?;
    if !listable(&directory) || relative.split('/').any(|segment| segment == ".git") {
        return Err(failed(
            "Directory must not be a network share or inside .git.".into(),
        ));
    }
    // The folders already open above this one: a link back to one would cycle.
    let mut visited = vec![real_root.clone()];
    let mut current = root.to_owned();
    for segment in relative.split('/').filter(|s| !s.is_empty()) {
        current = paths::join(&current, segment);
        visited.push(paths::real_path(&current).map_err(io)?);
    }
    let mut entries = Vec::new();
    for child in fs::read_dir(&directory).map_err(io)? {
        let child = child.map_err(io)?;
        let name = child.file_name().to_string_lossy().into_owned();
        let file_type = child.file_type().map_err(io)?;
        let kind = if name == ".git" {
            None
        } else if file_type.is_dir() {
            Some(EntryKind::Directory)
        } else if file_type.is_file() {
            Some(EntryKind::File)
        } else if file_type.is_symlink() {
            paths::real_path(&paths::join(&directory, &name))
                .ok()
                .filter(|real| listable(real))
                .and_then(|real| {
                    let info = fs::metadata(&real).ok()?;
                    if info.is_file() {
                        Some(EntryKind::File)
                    } else if info.is_dir()
                        && !visited.iter().any(|f| paths::is_within_real(&real, f))
                    {
                        Some(EntryKind::Directory)
                    } else {
                        None
                    }
                })
        } else {
            None
        };
        if let Some(kind) = kind {
            let path = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            entries.push(entry(path, kind));
        }
    }
    // Git refuses to classify paths beyond a symbolic link.
    let through_link = paths::relative_within(&real_root, &directory).as_deref() != Some(&relative);
    label_ignored(git, root, &relative, through_link, &mut entries);
    Ok(Entries {
        entries,
        truncated: false,
    })
}

fn git_output(git: &dyn Git, cwd: &str, args: &[&str], stdin: &[u8]) -> Option<git::Output> {
    git::collect(git, cwd, args, stdin, GIT_TIMEOUT, OUTPUT_MAX)
}

/// Marks the entries Git ignores. Without Git or a repository nothing is marked.
fn label_ignored(
    git: &dyn Git,
    root: &str,
    folder: &str,
    through_link: bool,
    entries: &mut [ProjectEntry],
) {
    let mut prefix = String::new();
    let mut cwd = root.to_owned();
    let check = |cwd: &str, prefix: &str, list: &[&str]| {
        let mut stdin = Vec::new();
        for path in list {
            stdin.extend_from_slice(b"./");
            stdin.extend_from_slice(&path.as_bytes()[prefix.len().min(path.len())..]);
            stdin.push(0);
        }
        let args = [
            "-c",
            "core.fsmonitor=false",
            "check-ignore",
            "-z",
            "--stdin",
        ];
        git_output(git, cwd, &args, &stdin)
    };
    // Git refuses paths inside a submodule (128) but still answers for nested clones.
    let segments: Vec<&str> = folder.split('/').filter(|s| !s.is_empty()).collect();
    for length in 1..=segments.len() {
        let candidate = segments[..length].join("/");
        if fs::symlink_metadata(Path::new(root).join(&candidate).join(".git")).is_err() {
            continue;
        }
        let probe = format!("{candidate}/.git");
        if check(&cwd, &prefix, &[&probe]).map(|o| o.code) != Some(128) {
            continue;
        }
        prefix = format!("{candidate}/");
        cwd = paths::join(root, &candidate);
    }
    let folder_in_repository = folder.get(prefix.len()..).unwrap_or_default();
    // An ignored folder answers for all its children; exit 0 means none is tracked.
    if entries.len() > IGNORE_CHECK_CHUNK
        && !folder_in_repository.is_empty()
        && !through_link
        && !has_wildcard(folder_in_repository)
        && check(&cwd, &prefix, &[folder]).map(|o| o.code) == Some(0)
    {
        entries
            .iter_mut()
            .for_each(|entry| entry.ignored = Some(true));
        return;
    }
    // check-ignore reads a path as a glob when it looks for tracked files, so
    // `[id]/page.tsx` counts as tracked when `i/page.tsx` is. Those go to status.
    let mut plain: Vec<&str> = Vec::new();
    let mut files = 0;
    for entry in entries.iter().filter(|e| !has_wildcard(&e.path)) {
        plain.push(&entry.path);
        files += usize::from(entry.kind == EntryKind::File);
    }
    if !through_link && files >= MIN_FILES_FOR_TRACKED_LOOKUP {
        let pathspec = if folder_in_repository.is_empty() {
            ":(glob)*".to_owned()
        } else {
            format!(":(glob){folder_in_repository}/*")
        };
        let args = [
            "-c",
            "core.fsmonitor=false",
            "ls-files",
            "-z",
            "--cached",
            "--",
            &pathspec,
        ];
        let tracked = git::collect(git, &cwd, &args, b"", GIT_TIMEOUT, 1024 * 1024)
            .filter(|o| o.code == 0 && !o.truncated && std::str::from_utf8(&o.stdout).is_ok());
        if let Some(tracked) = tracked {
            let tracked: HashSet<String> = git::records(&tracked.stdout).collect();
            plain.retain(|path| !tracked.contains(&path[prefix.len()..]));
        }
    }
    let mut ignored: HashSet<String> = HashSet::new();
    for chunk in plain.chunks(IGNORE_CHECK_CHUNK) {
        let Some(output) = check(&cwd, &prefix, chunk).filter(|o| matches!(o.code, 0 | 1)) else {
            break;
        };
        ignored.extend(
            git::records(&output.stdout)
                .map(|path| format!("{prefix}{}", path.strip_prefix("./").unwrap_or(&path))),
        );
    }
    let mut batches: Vec<Vec<&str>> = Vec::new();
    let mut length = usize::MAX;
    for entry in entries.iter().filter(|e| has_wildcard(&e.path)) {
        let path = &entry.path[prefix.len()..];
        if length.saturating_add(path.len()) > PATHSPEC_BATCH_CHARS {
            batches.push(Vec::new());
            length = 0;
        }
        if let Some(batch) = batches.last_mut() {
            batch.push(path);
        }
        length += path.len() + 1;
    }
    // status prints paths from the repository root; pathspecs are read from cwd.
    let status_prefix = (!batches.is_empty())
        .then(|| git_output(git, &cwd, &["rev-parse", "--show-prefix"], b""))
        .flatten()
        .filter(|o| o.code == 0)
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_owned()
        });
    if let Some(status_prefix) = status_prefix {
        for batch in batches {
            let mut args = vec![
                "--no-optional-locks",
                "--literal-pathspecs",
                "-c",
                "core.fsmonitor=false",
                "status",
                "--porcelain=v1",
                "-z",
                "--no-renames",
                "--ignored=matching",
                "--untracked-files=normal",
                "--",
            ];
            args.extend_from_slice(&batch);
            let Some(output) =
                git_output(git, &cwd, &args, b"").filter(|o| o.code == 0 && !o.truncated)
            else {
                continue;
            };
            let marker = format!("!! {status_prefix}");
            let found: HashSet<String> = git::records(&output.stdout)
                .filter_map(|record| record.strip_prefix(&marker).map(str::to_owned))
                .collect();
            // A matching folder is the entry itself or one of its parents.
            for path in batch {
                let hit = found.contains(path)
                    || found.contains(&format!("{path}/"))
                    || path
                        .match_indices('/')
                        .any(|(at, _)| found.contains(&path[..=at]));
                if hit {
                    ignored.insert(format!("{prefix}{path}"));
                }
            }
        }
    }
    for entry in entries {
        entry.ignored = ignored.contains(&entry.path).then_some(true);
    }
}

/// The ignored files of a workspace, leaving out folders that hold nothing else.
fn ignored_files(git: &dyn Git, root: &str, query: Option<&str>) -> IgnoredFiles {
    let query = query.unwrap_or_default().to_lowercase();
    let args: Vec<String> = [
        "-c",
        "core.fsmonitor=false",
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "--no-empty-directory",
        "-z",
    ]
    .map(str::to_owned)
    .into();
    let mut kept: Vec<String> = Vec::new();
    let mut truncated = false;
    let mut pending: Vec<u8> = Vec::new();
    let keep_smallest = |kept: &mut Vec<String>, truncated: &mut bool| {
        kept.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        if kept.len() > IGNORED_FILES_LIMIT {
            *truncated = true;
            kept.truncate(IGNORED_FILES_LIMIT);
        }
    };
    let request = git::GitRequest {
        cwd: Path::new(root),
        args: &args,
        stdin: b"",
        timeout: GIT_TIMEOUT,
    };
    let code = git.run(&request, &mut |chunk| {
        pending.extend_from_slice(chunk);
        let mut start = 0;
        while let Some(length) = pending[start..].iter().position(|&b| b == 0) {
            let entry = String::from_utf8_lossy(&pending[start..start + length]);
            start += length + 1;
            if !entry.is_empty() && !entry.ends_with('/') && entry.to_lowercase().contains(&query) {
                kept.push(entry.into_owned());
                if kept.len() > IGNORED_FILES_LIMIT * 4 {
                    keep_smallest(&mut kept, &mut truncated);
                }
            }
        }
        pending.drain(..start);
    });
    if !matches!(code, Ok(0)) {
        // Git refusing means no repository; a Git that did not finish means unknown.
        return IgnoredFiles {
            files: Vec::new(),
            truncated: code.is_err(),
        };
    }
    keep_smallest(&mut kept, &mut truncated);
    let files = kept
        .into_iter()
        .filter_map(|path| {
            // Following a link could stall on a slow or remote target.
            let info = fs::symlink_metadata(Path::new(root).join(&path)).ok()?;
            info.is_file().then_some(IgnoredFile {
                path,
                byte_length: info.len(),
            })
        })
        .collect();
    IgnoredFiles { files, truncated }
}

/// The index skips ignored folders, where agents often put worktrees. A path relative
/// to such a worktree is found only when it names an existing file exactly.
fn worktree_files(
    git: &dyn Git,
    cwd: &str,
    query: &str,
    indexed: &[ProjectEntry],
) -> Vec<ProjectEntry> {
    let trimmed = if cfg!(windows) {
        query.trim().replace('\\', "/")
    } else {
        query.trim().to_owned()
    };
    let mut relative = trimmed.as_str();
    while let Some(rest) = relative.strip_prefix("./") {
        relative = rest.trim_start_matches('/');
    }
    if !relative.contains('/')
        || relative.ends_with('/')
        || relative.contains('\0')
        || paths::is_absolute(relative)
        || paths::is_windows_drive_path(relative)
        || relative.starts_with(r"\\")
        || relative.split('/').any(|segment| segment == "..")
        || indexed.iter().any(|entry| {
            entry.kind == EntryKind::File
                && (entry.path == relative || entry.path.ends_with(&format!("/{relative}")))
        })
        || is_plain_main_checkout(cwd)
    {
        return Vec::new();
    }
    let real_cwd = paths::real_path(cwd).unwrap_or_else(|_| cwd.to_owned());
    let roots: Vec<String> = git::worktree_paths(git, cwd)
        .into_iter()
        .filter_map(|listed| {
            paths::relative_within(&real_cwd, &paths::resolve(&real_cwd, &listed))
                .filter(|below| !below.is_empty())
        })
        .collect();
    let is_file = |candidate: &str| {
        fs::metadata(Path::new(&real_cwd).join(candidate)).is_ok_and(|info| info.is_file())
    };
    let entry = |path: String| entry(path, EntryKind::File);
    // A pasted path may already name the worktree.
    if roots
        .iter()
        .any(|root| relative.starts_with(&format!("{root}/")))
        && is_file(relative)
    {
        return vec![entry(relative.to_owned())];
    }
    roots
        .iter()
        .map(|root| format!("{root}/{relative}"))
        .filter(|candidate| is_file(candidate))
        .map(entry)
        .collect()
}

/// A workspace too large for one listing keeps its links and newest files, with the
/// folders that lead to them, as the original's ranking did.
fn whole_listing(view: &View) -> Entries {
    let index = &*view.index;
    let over = index.files.len() + index.dirs.len() > LIST_MAX_ENTRIES;
    let mut files: Vec<&Item> = index.files.iter().collect();
    if files.len() > LIST_MAX_ENTRIES {
        files.select_nth_unstable_by_key(LIST_MAX_ENTRIES - 1, |item| {
            (
                !item.link,
                Reverse(view.facts.recency_of(&item.path)),
                Reverse(item.modified()),
                &item.path,
            )
        });
        files.truncate(LIST_MAX_ENTRIES);
    }
    let room = LIST_MAX_ENTRIES - files.len();
    let taken = || index.dirs.iter().take(room).map(Item::shown);
    let mut folders: HashSet<&str> = taken().collect();
    for mut path in files.iter().map(|item| item.shown()).chain(taken()) {
        while let Some((parent, _)) = path.rsplit_once('/') {
            if !folders.insert(parent) {
                break;
            }
            path = parent;
        }
    }
    let mut entries: Vec<ProjectEntry> = files
        .iter()
        .map(|item| entry(item.shown(), EntryKind::File))
        .chain(
            folders
                .into_iter()
                .map(|path| entry(path, EntryKind::Directory)),
        )
        .collect();
    entries.sort_unstable_by(|a, b| locale_compare(&a.path, &b.path));
    let truncated = index.truncated || over || entries.len() > LIST_MAX_ENTRIES;
    entries.truncate(LIST_MAX_ENTRIES);
    Entries { entries, truncated }
}
