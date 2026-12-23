//! The files of one root, held until a change on disk says they are out of date.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use ignore::gitignore::Gitignore;
use ignore::overrides::OverrideBuilder;
use ignore::{WalkBuilder, WalkState};
use notify::event::{EventKind, ModifyKind};
use notify::{RecursiveMode, Watcher};

use crate::git::{self, Git};
use crate::paths;

/// Past this many files the index stops and says it is truncated.
const MAX_FILES: usize = 500_000;
const SCAN_TIMEOUT: Duration = Duration::from_secs(15);
const IDLE_TTL: Duration = Duration::from_secs(15 * 60);
const UNWATCHED_TTL: Duration = Duration::from_secs(2);
const MAX_ROOTS: usize = 8;

/// Folders a root outside any repository has no ignore file to keep out.
const NON_GIT_IGNORED: &[&str] = &[
    "node_modules",
    "__pycache__",
    "venv",
    ".venv",
    "target/debug",
    "target/release",
    "target/rust-analyzer",
    "target/criterion",
    "go/pkg/mod",
    ".cargo/registry",
    ".rustup/toolchains",
    ".gradle/caches",
    ".m2/repository",
    ".npm/_cacache",
    ".pub-cache",
    #[cfg(not(windows))]
    ".local/state",
    #[cfg(windows)]
    "bin/Debug",
    #[cfg(windows)]
    "bin/Release",
    #[cfg(windows)]
    "Program Files",
    #[cfg(windows)]
    "Program Files (x86)",
    #[cfg(windows)]
    "AppData/Local",
    #[cfg(windows)]
    "AppData/Roaming",
];

pub(crate) struct Item {
    /// Relative, with `/` separators. A folder ends in `/`.
    pub path: Box<str>,
    /// Where the last name starts.
    pub name: u32,
    pub modified: u32,
    pub link: bool,
}

impl Item {
    fn new(path: String, modified: u32, link: bool) -> Self {
        let trimmed = path.strip_suffix('/').unwrap_or(&path);
        let name = trimmed.rfind('/').map_or(0, |at| at + 1) as u32;
        Self {
            path: path.into_boxed_str(),
            name,
            modified,
            link,
        }
    }

    /// The path as clients see it.
    pub(crate) fn shown(&self) -> &str {
        self.path.strip_suffix('/').unwrap_or(&self.path)
    }

    pub(crate) fn file_name(&self) -> &str {
        &self.shown()[self.name as usize..]
    }
}

#[derive(Default)]
pub(crate) struct Index {
    /// Sorted by folder, then name.
    pub files: Vec<Item>,
    /// Every folder that holds a file, sorted.
    pub dirs: Vec<Item>,
    pub truncated: bool,
}

struct Walked {
    files: Vec<Item>,
    /// Links to folders.
    links: Vec<Item>,
    /// Folders the walk entered, for the watcher.
    entered: HashSet<String>,
    truncated: bool,
}

fn relative(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?.to_str()?;
    Some(if cfg!(windows) {
        relative.replace('\\', "/")
    } else {
        relative.to_owned()
    })
}

fn modified_seconds(metadata: &std::fs::Metadata) -> u32 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |age| u32::try_from(age.as_secs()).unwrap_or(u32::MAX))
}

fn has_git_segment(path: &str) -> bool {
    path.split('/').any(|segment| segment == ".git")
}

/// A link is listed when it lands inside the root, outside `.git`, on a file or folder.
fn link_target(real_root: &str, path: &Path) -> Option<std::fs::Metadata> {
    let real = paths::real_path(path.to_str()?).ok()?;
    let inside = paths::is_within_real(real_root, &real);
    let below = paths::relative_within(real_root, &real)?;
    if !inside || has_git_segment(&below) {
        return None;
    }
    std::fs::metadata(&real).ok()
}

fn walk(root: &Path, real_root: &str, in_repository: bool) -> Walked {
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(!in_repository)
        .follow_links(false)
        .threads(std::thread::available_parallelism().map_or(4, |n| n.get().min(8)));
    if !in_repository {
        let mut overrides = OverrideBuilder::new(root);
        for folder in NON_GIT_IGNORED {
            // The patterns are constants that parse.
            let _ = overrides.add(&format!("!**/{folder}/"));
        }
        if let Ok(overrides) = overrides.build() {
            builder.overrides(overrides);
        }
    }
    builder.filter_entry(|entry| entry.file_name() != ".git");

    let collected = Mutex::new(Walked {
        files: Vec::new(),
        links: Vec::new(),
        entered: HashSet::from([String::new()]),
        truncated: false,
    });
    let deadline = Instant::now() + SCAN_TIMEOUT;
    builder.build_parallel().run(|| {
        let collected = &collected;
        Box::new(move |entry| {
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            if entry.depth() == 0 {
                return WalkState::Continue;
            }
            let Some(mut path) = relative(root, entry.path()) else {
                return WalkState::Continue;
            };
            let Some(file_type) = entry.file_type() else {
                return WalkState::Continue;
            };
            let found = if file_type.is_dir() {
                None
            } else if file_type.is_symlink() {
                link_target(real_root, entry.path())
            } else if file_type.is_file() {
                entry.metadata().ok()
            } else {
                None
            };
            let mut walked = collected.lock().unwrap_or_else(PoisonError::into_inner);
            if walked.files.len() >= MAX_FILES || Instant::now() > deadline {
                walked.truncated = true;
                return WalkState::Quit;
            }
            if file_type.is_dir() {
                walked.entered.insert(path);
            } else if let Some(metadata) = found {
                let link = file_type.is_symlink();
                if metadata.is_dir() {
                    path.push('/');
                    walked.links.push(Item::new(path, 0, true));
                } else if metadata.is_file() {
                    walked
                        .files
                        .push(Item::new(path, modified_seconds(&metadata), link));
                }
            }
            WalkState::Continue
        })
    });
    collected
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
}

/// What Git ignores that the walk does not know of (`info/exclude`, a repository's own
/// `core.excludesFile`), less what a `.ignore` file takes back.
fn git_ignored(root: &str, git: &dyn Git) -> HashSet<String> {
    let args = [
        "-c",
        "core.fsmonitor=false",
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "-z",
    ];
    let limit = 16 * 1024 * 1024;
    let output = git::collect(git, root, &args, b"", Duration::from_secs(10), limit)
        .filter(|output| output.code == 0 && !output.truncated);
    let Some(output) = output else {
        return HashSet::new();
    };
    let mut rules: HashMap<String, Option<Gitignore>> = HashMap::new();
    let root = PathBuf::from(root);
    git::records(&output.stdout)
        .filter_map(|entry| {
            let is_dir = entry.ends_with('/');
            let path = entry.trim_end_matches('/');
            let mut folder = path;
            while !folder.is_empty() {
                folder = folder.rfind('/').map_or("", |at| &folder[..at]);
                let file = rules.entry(folder.to_owned()).or_insert_with(|| {
                    let file = root.join(folder).join(".ignore");
                    file.is_file().then(|| Gitignore::new(file).0)
                });
                if let Some(file) = file {
                    let below = path[folder.len()..].trim_start_matches('/');
                    let decision = file.matched(below, is_dir);
                    if decision.is_whitelist() {
                        return None;
                    }
                    if decision.is_ignore() {
                        break;
                    }
                }
            }
            Some(path.to_owned())
        })
        .collect()
}

fn is_hidden(ignored: &HashSet<String>, path: &str) -> bool {
    !ignored.is_empty()
        && (ignored.contains(path)
            || path
                .match_indices('/')
                .any(|(at, _)| ignored.contains(&path[..at])))
}

pub(crate) fn in_repository(root: &str) -> bool {
    Path::new(root)
        .ancestors()
        .any(|folder| folder.join(".git").exists())
}

/// Builds the index of `root` and returns the folders the walk entered.
fn build(root: &str, git: &dyn Git) -> (Index, HashSet<String>) {
    let real_root = paths::real_path(root).unwrap_or_else(|_| root.to_owned());
    let in_repository = in_repository(&real_root);
    let (walked, ignored) = std::thread::scope(|scope| {
        let ignored = scope.spawn(|| {
            if in_repository {
                git_ignored(root, git)
            } else {
                HashSet::new()
            }
        });
        let walked = walk(Path::new(root), &real_root, in_repository);
        (walked, ignored.join().unwrap_or_default())
    });
    let mut files = walked.files;
    files.retain(|item| !is_hidden(&ignored, item.shown()));
    files.sort_unstable_by(|a, b| {
        a.path
            .split_at(a.name as usize)
            .cmp(&b.path.split_at(b.name as usize))
    });
    files.shrink_to_fit();

    let mut folders: HashMap<String, bool> = HashMap::new();
    let links: Vec<&Item> = walked
        .links
        .iter()
        .filter(|item| !is_hidden(&ignored, item.shown()))
        .collect();
    for item in files.iter().chain(links.iter().copied()) {
        let path = item.shown();
        for (at, _) in path.match_indices('/').rev() {
            if folders.insert(path[..=at].to_owned(), false).is_some() {
                break;
            }
        }
    }
    for link in links {
        folders.insert(link.path.to_string(), true);
    }
    let mut dirs: Vec<Item> = folders
        .into_iter()
        .map(|(path, link)| Item::new(path, 0, link))
        .collect();
    dirs.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let index = Index {
        files,
        dirs,
        truncated: walked.truncated,
    };
    (index, walked.entered)
}

/// Marks an index stale when something is added, removed or renamed where it looked.
fn watch(
    root: &str,
    stale: Arc<AtomicBool>,
    entered: Arc<OnceLock<HashSet<String>>>,
) -> notify::Result<notify::RecommendedWatcher> {
    let base = PathBuf::from(root);
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            stale.store(true, Ordering::Release);
            return;
        };
        let moved = matches!(
            event.kind,
            EventKind::Create(_)
                | EventKind::Remove(_)
                | EventKind::Modify(ModifyKind::Name(_))
                | EventKind::Any
                | EventKind::Other
        );
        if event.need_rescan() {
            stale.store(true, Ordering::Release);
        }
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        for path in &event.paths {
            let Some(path) = relative(&base, path) else {
                continue;
            };
            let (parent, name) = path.rsplit_once('/').unwrap_or(("", &path));
            let rules = matches!(name, ".gitignore" | ".ignore") || path == ".git/info/exclude";
            let seen = || entered.get().is_none_or(|folders| folders.contains(parent));
            if rules || (moved && !has_git_segment(&path) && seen()) {
                stale.store(true, Ordering::Release);
            }
        }
    })?;
    // One handle covers the tree on Windows. Elsewhere folders are added after the walk,
    // so that ignored trees cost no watches.
    #[cfg(windows)]
    watcher.watch(Path::new(root), RecursiveMode::Recursive)?;
    #[cfg(not(windows))]
    watcher.watch(Path::new(root), RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

#[cfg(windows)]
fn watch_folders(_: &mut notify::RecommendedWatcher, _: &str, _: &HashSet<String>) -> bool {
    true
}

#[cfg(not(windows))]
fn watch_folders(
    watcher: &mut notify::RecommendedWatcher,
    root: &str,
    folders: &HashSet<String>,
) -> bool {
    let mut paths = watcher.paths_mut();
    let added = folders
        .iter()
        .filter(|folder| !folder.is_empty())
        .all(|folder| {
            paths
                .add(&Path::new(root).join(folder), RecursiveMode::NonRecursive)
                .is_ok()
        });
    let info = Path::new(root).join(".git/info");
    if info.is_dir() {
        let _ = paths.add(&info, RecursiveMode::NonRecursive);
    }
    paths.commit().is_ok() && added
}

struct Held {
    index: Arc<Index>,
    stale: Arc<AtomicBool>,
    built: Instant,
    /// `None` when the folder cannot be watched: the index then ages out quickly.
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Held {
    fn build(root: &str, git: &dyn Git) -> Self {
        let stale = Arc::new(AtomicBool::new(false));
        let entered = Arc::new(OnceLock::new());
        let mut watcher = watch(root, Arc::clone(&stale), Arc::clone(&entered))
            .inspect_err(|error| tracing::warn!(%error, root, "cannot watch workspace"))
            .ok();
        let (index, folders) = build(root, git);
        if watcher
            .as_mut()
            .is_some_and(|watcher| !watch_folders(watcher, root, &folders))
        {
            tracing::warn!(root, "cannot watch every folder of the workspace");
            watcher = None;
        }
        let _ = entered.set(folders);
        Self {
            index: Arc::new(index),
            stale,
            built: Instant::now(),
            _watcher: watcher,
        }
    }

    fn is_current(&self) -> bool {
        !self.stale.load(Ordering::Acquire)
            && (self._watcher.is_some() || self.built.elapsed() < UNWATCHED_TTL)
    }
}

struct Root {
    path: String,
    used: Instant,
    held: Arc<Mutex<Option<Held>>>,
}

/// Indexes by root. An idle one is dropped at the next call: nothing runs on a timer.
#[derive(Default)]
pub(crate) struct Indexes {
    roots: Mutex<Vec<Root>>,
}

impl Indexes {
    fn roots(&self) -> std::sync::MutexGuard<'_, Vec<Root>> {
        self.roots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn get(&self, root: &str, git: &dyn Git) -> Arc<Index> {
        let held = {
            let mut roots = self.roots();
            roots.retain(|entry| entry.path == root || entry.used.elapsed() < IDLE_TTL);
            if let Some(entry) = roots.iter_mut().find(|entry| entry.path == root) {
                entry.used = Instant::now();
                Arc::clone(&entry.held)
            } else {
                if roots.len() >= MAX_ROOTS
                    && let Some(oldest) = (0..roots.len()).min_by_key(|&i| roots[i].used)
                {
                    roots.swap_remove(oldest);
                }
                let held = Arc::default();
                roots.push(Root {
                    path: root.to_owned(),
                    used: Instant::now(),
                    held: Arc::clone(&held),
                });
                held
            }
        };
        let mut slot = held.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.as_ref().filter(|held| held.is_current()) {
            Some(held) => Arc::clone(&held.index),
            None => {
                *slot = None;
                Arc::clone(&slot.insert(Held::build(root, git)).index)
            }
        }
    }

    /// Makes the next call read the disk again.
    pub(crate) fn invalidate(&self, root: &str) {
        let held = self
            .roots()
            .iter()
            .find(|entry| entry.path == root)
            .map(|entry| Arc::clone(&entry.held));
        if let Some(held) = held
            && let Some(held) = held.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
        {
            held.stale.store(true, Ordering::Release);
        }
    }
}
