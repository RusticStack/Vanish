//! The files of one root and what Git says about them. A watcher notes what changed;
//! the next request brings the index up to date on a thread of its own and waits for
//! it briefly, so a large rebuild answers from the files as they were.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use ignore::gitignore::Gitignore;
use ignore::overrides::OverrideBuilder;
use ignore::{WalkBuilder, WalkState};
use notify::event::{EventKind, ModifyKind};
use notify::{RecursiveMode, Watcher};

use crate::git::{self, Git};
use crate::gitfacts::{self, Facts, Repository};
use crate::grams::Grams;
use crate::paths;
use crate::types::{Cancel, Entries};

/// Past this many files the index stops and says it is truncated.
const MAX_FILES: usize = 500_000;
const SCAN_TIMEOUT: Duration = Duration::from_secs(15);
const IDLE_TTL: Duration = Duration::from_secs(15 * 60);
const UNWATCHED_TTL: Duration = Duration::from_secs(2);
const MAX_ROOTS: usize = 8;
/// How long a request waits for an update before it answers from what is there.
const UPDATE_WAIT: Duration = Duration::from_millis(300);
/// Past this many changed files the whole workspace is read again.
const MAX_CHANGED: usize = 256;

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
    modified: AtomicU32,
    pub link: bool,
}

impl Item {
    fn new(path: String, modified: u32, link: bool) -> Self {
        let trimmed = path.strip_suffix('/').unwrap_or(&path);
        let name = trimmed.rfind('/').map_or(0, |at| at + 1) as u32;
        Self {
            path: path.into_boxed_str(),
            name,
            modified: AtomicU32::new(modified),
            link,
        }
    }

    /// Seconds since 1970.
    pub(crate) fn modified(&self) -> u32 {
        self.modified.load(Ordering::Relaxed)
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

impl Index {
    fn file(&self, path: &str) -> Option<&Item> {
        let name = path.rfind('/').map_or(0, |at| at + 1);
        let at = self
            .files
            .binary_search_by(|item| {
                item.path
                    .split_at(item.name as usize)
                    .cmp(&path.split_at(name))
            })
            .ok()?;
        self.files.get(at)
    }
}

pub(crate) type ModifiedOrder = Box<[(u32, usize)]>;

/// What a request reads: the files, and Git's view of them.
#[derive(Clone, Default)]
pub(crate) struct View {
    pub index: Arc<Index>,
    pub facts: Arc<Facts>,
    /// The whole listing, made when first asked for.
    pub listing: Arc<OnceLock<Entries>>,
    /// Non-link file indices with their `modified` snapshot, sorted newest-first, then by path.
    pub by_modified: Arc<OnceLock<ModifiedOrder>>,
    /// Stable `Grams` slot id for each entry in `index.files` (`u32::MAX` when unplaced).
    /// Safe to keep across `update()` because `Shared` keeps one append-only `Grams`.
    pub gram_slots: Arc<OnceLock<Box<[u32]>>>,
    /// Files have been added or removed since, and reading them took too long to wait.
    pub behind: bool,
}

impl View {
    /// Whether files may be missing from it.
    pub(crate) fn partial(&self) -> bool {
        self.behind || self.index.truncated
    }

    pub(crate) fn by_modified(&self) -> &[(u32, usize)] {
        self.by_modified.get_or_init(|| {
            let mut files: Vec<(std::cmp::Reverse<u32>, &str, usize)> = self
                .index
                .files
                .iter()
                .enumerate()
                .filter(|(_, item)| !item.link)
                .map(|(at, item)| (std::cmp::Reverse(item.modified()), &*item.path, at))
                .collect();
            files.sort_unstable();
            files
                .into_iter()
                .map(|(std::cmp::Reverse(modified), _, at)| (modified, at))
                .collect()
        })
    }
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

/// A failure that says nothing about the file: not a refusal, and not a deletion.
fn may_read_later(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotFound, PermissionDenied};
    !matches!(error.kind(), NotFound | PermissionDenied)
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
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    if error.io_error().is_some_and(may_read_later) {
                        lock(collected).truncated = true;
                    }
                    return WalkState::Continue;
                }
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
                entry
                    .metadata()
                    .inspect_err(|error| {
                        if error.io_error().is_some_and(may_read_later) {
                            lock(collected).truncated = true;
                        }
                    })
                    .ok()
            } else {
                None
            };
            let mut walked = lock(collected);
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
fn git_ignored(root: &str, git: &dyn Git) -> Option<HashSet<String>> {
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
    // `None` when it did not run, or ran out of time.
    let output = git::collect(git, root, &args, b"", Duration::from_secs(10), limit)?;
    if output.code != 0 {
        return Some(HashSet::new());
    }
    if output.truncated {
        return None;
    }
    let mut rules: HashMap<String, Option<Gitignore>> = HashMap::new();
    let root = PathBuf::from(root);
    let hidden = git::records(&output.stdout)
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
        .collect();
    Some(hidden)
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

fn index_of(walked: Walked, ignored: &HashSet<String>) -> (Index, HashSet<String>) {
    let mut files = walked.files;
    files.retain(|item| !is_hidden(ignored, item.shown()));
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
        .filter(|item| !is_hidden(ignored, item.shown()))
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

/// What changed since the last update.
#[derive(Default)]
struct Pending {
    /// Something was added, removed or renamed, or the ignore rules changed.
    rebuild: bool,
    status: bool,
    commits: bool,
    /// Files written in place.
    written: BTreeSet<String>,
}

impl Pending {
    fn is_empty(&self) -> bool {
        !(self.rebuild || self.status || self.commits) && self.written.is_empty()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the watcher writes to. Kept apart from [`Shared`], which holds the watcher.
struct Events {
    base: PathBuf,
    pending: Mutex<Pending>,
    /// `None` until the first walk: every folder counts as one it entered.
    entered: Mutex<Option<HashSet<String>>>,
    /// The repository's own folders, the worktree's first.
    git_folders: OnceLock<[PathBuf; 2]>,
    grams: Arc<Mutex<Grams>>,
}

impl Events {
    fn note(&self, event: notify::Result<notify::Event>) {
        let Ok(event) = event else {
            return self.lost();
        };
        if event.need_rescan() {
            return self.lost();
        }
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        let moved = matches!(
            event.kind,
            EventKind::Create(_)
                | EventKind::Remove(_)
                | EventKind::Modify(ModifyKind::Name(_))
                | EventKind::Any
                | EventKind::Other
        );
        for path in &event.paths {
            if let Some(name) = self
                .git_folders
                .get()
                .and_then(|folders| folders.iter().find_map(|f| relative(f, path)))
            {
                self.note_git(&name);
            } else if let Some(path) = relative(&self.base, path) {
                self.note_file(path, moved);
            }
        }
    }

    fn lost(&self) {
        lock(&self.grams).clear();
        let mut pending = lock(&self.pending);
        pending.rebuild = true;
        pending.commits = true;
    }

    /// A change inside the repository's folder: staging, a commit, a branch switch.
    fn note_git(&self, name: &str) {
        let mut pending = lock(&self.pending);
        match name {
            "index" => pending.status = true,
            "HEAD" | "packed-refs" => {
                pending.status = true;
                pending.commits = true;
            }
            "info/exclude" => pending.rebuild = true,
            _ if name.starts_with("refs/") && !name.ends_with(".lock") => {
                pending.status = true;
                pending.commits = true;
            }
            _ => {}
        }
    }

    fn note_file(&self, path: String, moved: bool) {
        if has_git_segment(&path) {
            // Until the repository's folders are known.
            if let Some(name) = path.strip_prefix(".git/") {
                self.note_git(name);
            }
            return;
        }
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", &path));
        let rules = matches!(name, ".gitignore" | ".ignore");
        let seen = lock(&self.entered)
            .as_ref()
            .is_none_or(|folders| folders.contains(parent));
        if !seen && !rules {
            return;
        }
        lock(&self.grams).forget(&path);
        let mut pending = lock(&self.pending);
        if rules || moved || pending.written.len() >= MAX_CHANGED {
            pending.rebuild = true;
        } else {
            pending.written.insert(path);
        }
    }
}

struct State {
    view: Option<View>,
    built: Instant,
    working: bool,
    /// Updates finished.
    passes: u64,
    /// The update under way reads the folder again.
    rebuilding: bool,
}

struct Shared {
    root: String,
    git: Arc<dyn Git>,
    state: Mutex<State>,
    changed: Condvar,
    events: Arc<Events>,
    watcher: Mutex<Watch>,
}

enum Watch {
    /// Set up by the first build, off the callers' threads: the disk may hang.
    Unset,
    /// The folder cannot be watched: the index ages out quickly instead.
    Failed,
    On(notify::RecommendedWatcher),
}

fn watch(root: &str, events: Arc<Events>) -> notify::Result<notify::RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |event| events.note(event))?;
    // One handle covers the tree on Windows. Elsewhere folders are added after the walk,
    // so that ignored trees cost no watches.
    let mode = if cfg!(windows) {
        RecursiveMode::Recursive
    } else {
        RecursiveMode::NonRecursive
    };
    watcher.watch(Path::new(root), mode)?;
    Ok(watcher)
}

/// Watches what the root's own watch does not reach.
fn watch_more(shared: &Shared, folders: &HashSet<String>, repository: Option<&Repository>) {
    let mut held = lock(&shared.watcher);
    let Watch::On(watcher) = &mut *held else {
        return;
    };
    let root = Path::new(&shared.root);
    let mut complete = true;
    if !cfg!(windows) {
        for folder in folders.iter().filter(|folder| !folder.is_empty()) {
            complete &= watcher
                .watch(&root.join(folder), RecursiveMode::NonRecursive)
                .is_ok();
        }
    }
    if let Some(repository) = repository {
        let git_folders = [repository.git_dir.clone(), repository.common_dir.clone()];
        if shared.events.git_folders.set(git_folders).is_ok() {
            // On Windows the root's watch already covers a repository inside it.
            let covered = |path: &Path| cfg!(windows) && path.starts_with(root);
            let flat = [
                repository.git_dir.clone(),
                repository.common_dir.clone(),
                repository.common_dir.join("info"),
            ];
            for path in flat.iter().filter(|path| !covered(path) && path.is_dir()) {
                complete &= watcher.watch(path, RecursiveMode::NonRecursive).is_ok();
            }
            let refs = repository.common_dir.join("refs");
            if !covered(&refs) && refs.is_dir() {
                complete &= watcher.watch(&refs, RecursiveMode::Recursive).is_ok();
            }
        }
    }
    if !complete {
        tracing::warn!(root = %shared.root, "cannot watch every folder of the workspace");
        *held = Watch::Failed;
    }
}

/// Reads the whole workspace: its files, then Git's view of them. `commits` is what the
/// last commits gave, if none has been made since.
fn build(shared: &Shared, commits: Option<HashMap<Box<str>, u16>>) -> View {
    let root = shared.root.as_str();
    let git = &*shared.git;
    {
        let mut held = lock(&shared.watcher);
        if matches!(*held, Watch::Unset) {
            *held = match watch(root, Arc::clone(&shared.events)) {
                Ok(watcher) => Watch::On(watcher),
                Err(error) => {
                    tracing::warn!(%error, root, "cannot watch workspace");
                    Watch::Failed
                }
            };
        }
    }
    let real_root = paths::real_path(root).unwrap_or_else(|_| root.to_owned());
    let in_repository = in_repository(&real_root);
    let need_recency = in_repository && commits.is_none();
    let (walked, (repository, head_info), ignored, status_raw, recency_inputs) =
        std::thread::scope(|scope| {
            let repo_head = scope.spawn(|| {
                if in_repository {
                    gitfacts::repository_and_head(git, root)
                } else {
                    (None, None)
                }
            });
            let ignored = scope.spawn(|| {
                if in_repository {
                    git_ignored(root, git)
                } else {
                    Some(HashSet::new())
                }
            });
            let status_raw = scope.spawn(|| {
                in_repository
                    .then(|| gitfacts::status_output(git, root, &[]))
                    .flatten()
            });
            let recency_inputs =
                scope.spawn(|| need_recency.then(|| gitfacts::recency_inputs(git, root)));
            let walked = walk(Path::new(root), &real_root, in_repository);
            (
                walked,
                repo_head.join().unwrap_or((None, None)),
                ignored.join().ok().flatten(),
                status_raw.join().ok().flatten(),
                recency_inputs.join().ok().flatten(),
            )
        });
    let status = repository
        .as_ref()
        .zip(status_raw)
        .map(|(repository, out)| gitfacts::parse_status(&out, repository));
    let recency = if let Some(commits) = commits {
        commits
    } else if repository.is_some()
        && let Some(inputs) = recency_inputs
    {
        let head = head_info
            .as_ref()
            .map(|(head, branch)| (head.as_str(), branch.as_str()));
        gitfacts::recency_with_inputs(git, root, head, inputs)
    } else {
        HashMap::new()
    };
    let mut walked = walked;
    // Without the list, what is excluded would stand among the files.
    walked.truncated |= ignored.is_none();
    let status_unknown = in_repository && status.is_none();
    let (index, entered) = index_of(walked, &ignored.unwrap_or_default());
    watch_more(shared, &entered, repository.as_ref());
    *lock(&shared.events.entered) = Some(entered);
    View {
        index: Arc::new(index),
        facts: Arc::new(Facts {
            status: status.unwrap_or_default(),
            recency,
            status_unknown,
        }),
        listing: Arc::default(),
        by_modified: Arc::default(),
        gram_slots: Arc::default(),
        behind: false,
    }
}

/// Catches up with files written in place and with Git, without reading the tree again.
fn update(shared: &Shared, view: View, pending: Pending) -> View {
    let root = shared.root.as_str();
    let git = &*shared.git;
    let written: Vec<String> = pending
        .written
        .into_iter()
        .filter(|path| {
            let Some(item) = view.index.file(path) else {
                return false;
            };
            if let Ok(metadata) = std::fs::symlink_metadata(Path::new(root).join(path)) {
                item.modified
                    .store(modified_seconds(&metadata), Ordering::Relaxed);
            }
            true
        })
        .collect();
    if written.is_empty() && !pending.status && !pending.commits {
        return view;
    }
    let mut facts = (*view.facts).clone();
    let Some(repository) = gitfacts::repository(git, root) else {
        facts.status_unknown = in_repository(root);
        return View {
            facts: Arc::new(facts),
            by_modified: Arc::default(),
            ..view
        };
    };
    if pending.status {
        let status = gitfacts::status(git, root, &repository, &[]);
        facts.status_unknown = status.is_none();
        if let Some(status) = status {
            facts.status = status;
        }
    } else if !written.is_empty() {
        match gitfacts::status(git, root, &repository, &written) {
            Some(status) => {
                for path in &written {
                    facts.status.remove(path.as_str());
                }
                facts.status.extend(status);
            }
            None => facts.status_unknown = true,
        }
    }
    if pending.commits {
        facts.recency = gitfacts::recency(git, root);
    }
    View {
        index: view.index,
        facts: Arc::new(facts),
        listing: Arc::default(),
        by_modified: Arc::default(),
        gram_slots: view.gram_slots,
        behind: false,
    }
}

/// Updates until nothing is left to do, then ends: no thread waits while idle.
fn work(shared: &Shared) {
    loop {
        let (pending, view) = {
            let mut state = lock(&shared.state);
            let pending = std::mem::take(&mut *lock(&shared.events.pending));
            if pending.is_empty() && state.view.is_some() {
                state.working = false;
                shared.changed.notify_all();
                return;
            }
            state.rebuilding = pending.rebuild;
            (pending, state.view.clone())
        };
        let view = match view {
            Some(view) if !pending.rebuild => update(shared, view, pending),
            Some(view) if !pending.commits => build(shared, Some(view.facts.recency.clone())),
            _ => build(shared, None),
        };
        let mut state = lock(&shared.state);
        state.view = Some(view);
        state.built = Instant::now();
        state.passes += 1;
        state.rebuilding = false;
        shared.changed.notify_all();
    }
}

impl Shared {
    fn new(root: &str, git: Arc<dyn Git>) -> Arc<Self> {
        let events = Arc::new(Events {
            base: PathBuf::from(root),
            pending: Mutex::default(),
            entered: Mutex::default(),
            git_folders: OnceLock::new(),
            grams: Arc::default(),
        });
        Arc::new(Self {
            root: root.to_owned(),
            git,
            state: Mutex::new(State {
                view: None,
                built: Instant::now(),
                working: false,
                passes: 0,
                rebuilding: false,
            }),
            changed: Condvar::new(),
            events,
            watcher: Mutex::new(Watch::Unset),
        })
    }

    /// The view after what is known to have changed, or the one at hand, marked as
    /// behind, if that takes long. `wait` is for the whole update, after an explicit refresh or a first use.
    fn view(self: &Arc<Self>, wait: bool, cancel: &Cancel) -> View {
        // A try-lock: while folders are being added the folder is watched.
        let unwatched = self
            .watcher
            .try_lock()
            .is_ok_and(|watcher| matches!(*watcher, Watch::Failed));
        let mut state = lock(&self.state);
        if unwatched && state.view.is_some() && state.built.elapsed() > UNWATCHED_TTL {
            lock(&self.events.pending).rebuild = true;
        }
        let dirty = !lock(&self.events.pending).is_empty();
        if (dirty || state.view.is_none()) && !state.working {
            state.working = true;
            let shared = Arc::clone(self);
            if std::thread::Builder::new()
                .spawn(move || work(&shared))
                .is_err()
            {
                state.working = false;
            }
        }
        // An update under way may have started before the latest change.
        let target = state.passes + u64::from(state.working) + u64::from(state.working && dirty);
        let limit = if wait || state.view.is_none() {
            SCAN_TIMEOUT + Duration::from_secs(2)
        } else {
            UPDATE_WAIT
        };
        let started = Instant::now();
        while state.working
            && state.passes < target
            && started.elapsed() < limit
            && !cancel.is_cancelled()
        {
            state = self
                .changed
                .wait_timeout(state, Duration::from_millis(10))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let behind = (state.passes < target || !state.working)
            && (state.rebuilding || lock(&self.events.pending).rebuild);
        let view = state.view.clone().unwrap_or_else(|| View {
            index: Arc::new(Index {
                truncated: true,
                ..Index::default()
            }),
            ..View::default()
        });
        View { behind, ..view }
    }
}

struct Root {
    shared: Arc<Shared>,
    used: Instant,
    /// Set by an explicit refresh: the next request waits for the disk to be read.
    refresh: bool,
}

/// Indexes by root. An idle one is dropped at the next call: nothing runs on a timer.
pub(crate) struct Indexes {
    git: Arc<dyn Git>,
    roots: Mutex<Vec<Root>>,
}

impl Indexes {
    pub(crate) fn new(git: Arc<dyn Git>) -> Self {
        Self {
            git,
            roots: Mutex::default(),
        }
    }

    pub(crate) fn get(&self, root: &str, cancel: &Cancel) -> (View, Arc<Mutex<Grams>>) {
        let (shared, refresh) = {
            let mut roots = lock(&self.roots);
            roots.retain(|entry| entry.shared.root == root || entry.used.elapsed() < IDLE_TTL);
            if let Some(entry) = roots.iter_mut().find(|entry| entry.shared.root == root) {
                entry.used = Instant::now();
                (
                    Arc::clone(&entry.shared),
                    std::mem::take(&mut entry.refresh),
                )
            } else {
                if roots.len() >= MAX_ROOTS
                    && let Some(oldest) = (0..roots.len()).min_by_key(|&i| roots[i].used)
                {
                    roots.swap_remove(oldest);
                }
                let shared = Shared::new(root, Arc::clone(&self.git));
                roots.push(Root {
                    shared: Arc::clone(&shared),
                    used: Instant::now(),
                    refresh: false,
                });
                (shared, false)
            }
        };
        let view = shared.view(refresh, cancel);
        (view, Arc::clone(&shared.events.grams))
    }

    /// Makes the next call read the disk again.
    pub(crate) fn invalidate(&self, root: &str) {
        let mut roots = lock(&self.roots);
        if let Some(entry) = roots.iter_mut().find(|entry| entry.shared.root == root) {
            entry.refresh = true;
            let mut pending = lock(&entry.shared.events.pending);
            pending.rebuild = true;
            pending.commits = true;
        }
    }
}
