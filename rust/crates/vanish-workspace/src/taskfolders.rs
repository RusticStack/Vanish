//! A thread's folder mirroring a project: one worktree per repository on one branch. Everything
//! here blocks; call it from a blocking thread.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use sha2::{Digest, Sha256};
use vanish_contracts::{
    ProjectId, ProjectTrackedFolder, TaskFolder, TaskFolderErrorOperation as Operation,
    TaskFolderRepository, ThreadId, WorktreeLayoutCommand, WorktreeLayoutCommandKind as Kind,
};

use crate::folders;
use crate::lease::{Leases, Turns};
use crate::paths;
use crate::project;
use crate::types::Cancel;

const REPOSITORY_CONCURRENCY: usize = 4;
const DEFAULT_REPOSITORIES_MAX: usize = 8;

#[derive(Debug, Clone, thiserror::Error)]
#[error("{detail}")]
pub struct TaskError {
    pub operation: Operation,
    pub detail: String,
}

fn error(operation: Operation, detail: impl Into<String>) -> TaskError {
    TaskError {
        operation,
        detail: detail.into(),
    }
}

/// Why Git or the host could not do something.
#[derive(Debug, Clone)]
pub struct Failure {
    pub detail: String,
    /// Git refused to make the branch, which another creation made first.
    pub branch_refused: bool,
}

impl Failure {
    pub fn new(detail: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
            branch_refused: false,
        }
    }
}

fn failed<E: Into<Failure>>(operation: Operation, what: &str) -> impl FnOnce(E) -> TaskError {
    move |cause| error(operation, format!("{what}: {}", cause.into().detail))
}

impl From<io::Error> for Failure {
    fn from(cause: io::Error) -> Self {
        Self::new(cause.to_string())
    }
}

impl From<String> for Failure {
    fn from(detail: String) -> Self {
        Self::new(detail)
    }
}

pub struct NewWorktree<'a> {
    pub repository: &'a str,
    pub ref_name: &'a str,
    /// `None` checks `ref_name` itself out.
    pub new_ref_name: Option<&'a str>,
    pub base_ref_name: Option<&'a str>,
    pub path: &'a str,
}

/// How far a checkout under way has come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claimed {
    Branch,
    Worktree,
    /// Copies the ignored files that `.worktreeinclude` names: so many of so many are done.
    Files(usize, usize),
    /// Some of those files are missing there; this says which.
    NotCopied(String),
}

/// What task folders need of Git.
pub trait Worktrees: Send + Sync {
    fn has_commit(&self, cwd: &str, ref_name: &str) -> Result<bool, Failure>;
    fn remote_exists(&self, cwd: &str, remote: &str) -> Result<bool, Failure>;
    fn remote_branch_exists(&self, cwd: &str, remote: &str, branch: &str) -> Result<bool, Failure>;
    /// Fetches the start of a new worktree: its commit and `remote/branch`. `from` names
    /// them for a branch with no local copy.
    fn fetch_base_commit(
        &self,
        cwd: &str,
        ref_name: &str,
        from: Option<(&str, &str)>,
    ) -> Result<Option<(String, String)>, Failure>;
    fn default_branch(&self, cwd: &str, remote: &str) -> Option<String>;
    fn current_branch(&self, cwd: &str) -> Option<String>;
    fn local_branches(&self, cwd: &str) -> Result<Vec<String>, Failure>;
    /// A cancelled call removes a worktree it had not yet reported as claimed.
    fn create_worktree(
        &self,
        request: &NewWorktree<'_>,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Claimed),
    ) -> Result<(), Failure>;
    fn remove_worktree(
        &self,
        cwd: &str,
        path: &str,
        force: bool,
        allow_untracked: bool,
    ) -> Result<(), Failure>;
    fn delete_branch(&self, cwd: &str, branch: &str) -> Result<(), Failure>;
    fn prune_worktrees(&self, cwd: &str) -> Result<(), Failure>;
    fn rename_branch(&self, cwd: &str, old: &str, new: &str) -> Result<(), Failure>;
    fn primary_remote(&self, cwd: &str) -> Option<String>;
    /// The remote tracking ref a push left for `branch`.
    fn published_branch_ref(&self, cwd: &str, branch: &str) -> Result<Option<String>, Failure>;
    fn remote_tracking_commit(
        &self,
        cwd: &str,
        ref_name: &str,
        remote: &str,
    ) -> Result<String, Failure>;
    fn update_submodules(&self, repository: &str, worktree: &str) -> Result<(), Failure>;
}

#[derive(Debug, Clone)]
pub struct Project {
    pub id: ProjectId,
    pub title: String,
    pub workspace_root: String,
    pub tracked_folders: Vec<ProjectTrackedFolder>,
}

/// A thread that is not deleted.
#[derive(Debug, Clone)]
pub struct Thread {
    pub project_id: ProjectId,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
}

/// What task folders need of the rest of the server.
pub trait TaskHost: Send + Sync {
    fn project(&self, id: &ProjectId) -> Result<Option<Project>, String>;
    /// The projects that are not deleted.
    fn projects(&self) -> Result<Vec<Project>, String>;
    fn thread(&self, id: &ThreadId) -> Result<Option<Thread>, String>;
    /// Every thread's worktree, archived ones included.
    fn thread_worktrees(&self) -> Result<Vec<(ThreadId, String)>, String>;

    /// The row of `task_folders` with the longest root whose `root` or `real_root` is one of
    /// `candidates`.
    fn find_task_folder(&self, candidates: &[String]) -> Result<Option<TaskFolder>, String>;
    /// Inserts, or updates all but the project of the row at `root`.
    fn put_task_folder(&self, folder: &TaskFolder, real_root: &str) -> Result<(), String>;
    fn remove_task_folder(&self, root: &str) -> Result<(), String>;

    /// Where new worktrees go; `None` when the setting names no usable folder.
    fn worktrees_directory(&self) -> Option<String>;
    /// Every folder worktrees have been made in: the default and each usable setting, past
    /// ones included.
    fn managed_worktree_directories(&self) -> Vec<String>;
    fn start_from_origin(&self, project: &ProjectId) -> Result<bool, String>;

    /// The stored [`command_hash`] of the command a person approved.
    fn approved_command_hash(
        &self,
        project: &ProjectId,
        kind: Kind,
    ) -> Result<Option<String>, String>;
    /// Runs `command` in the system shell in `folder` with the server's environment, without
    /// inherited repository variables, plus `env`; ten minutes at most.
    fn run_layout_command(
        &self,
        folder: &str,
        command: &str,
        env: &[(&'static str, String)],
        cancel: &Cancel,
    ) -> Result<(), String>;
}

/// Whether the project's own commands may run for who asks. Asked again each time a
/// command's turn comes, since a thread's modes can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectCommands {
    Permitted,
    AgentBelowFullAccess,
}

pub type Permission<'a> = &'a (dyn Fn() -> ProjectCommands + Sync);

/// What an approval is of: the text itself, so one changed character asks again.
#[must_use]
pub fn command_hash(command: &str) -> String {
    hex(&Sha256::digest(command.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What a new task folder will hold, decided before anything is created.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub project_id: ProjectId,
    pub project_root: String,
    pub project_is_repository: bool,
    pub anchor: String,
    /// The tracked Git folders that get a worktree.
    pub repositories: Vec<ProjectTrackedFolder>,
    /// Paths in `repositories` nobody chose: one that fails is left out.
    pub optional_repositories: Vec<String>,
    pub tracked_repositories: Vec<String>,
    /// The project's own `worktreeLayout.create` makes the checkouts.
    pub lays_out_folder: bool,
}

/// Refuses a plan for a plain project folder that leaves out every tracked repository.
pub fn require_some_repository(plan: Option<&Plan>) -> Result<(), TaskError> {
    let Some(plan) = plan.filter(|plan| {
        !plan.project_is_repository
            && !plan.lays_out_folder
            && plan.repositories.is_empty()
            && !plan.tracked_repositories.is_empty()
    }) else {
        return Ok(());
    };
    let tracked = plan.tracked_repositories.len();
    Err(error(
        Operation::Plan,
        if tracked > DEFAULT_REPOSITORIES_MAX {
            format!(
                "The project tracks {tracked} repositories, more than the {DEFAULT_REPOSITORIES_MAX} a worktree gets by default, so the worktree would hold none of them."
            )
        } else {
            "None of the project's repositories can get a worktree, so the worktree would hold none of them.".to_owned()
        },
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub name: String,
    pub path: String,
    pub detail: String,
}

/// What a thread shows for the repositories and files its task folder went without.
#[must_use]
pub fn left_out_detail(created: &Created) -> Option<String> {
    let skipped = &created.skipped;
    let details: Vec<&str> = skipped
        .iter()
        .map(|repository| repository.detail.trim_end_matches('.'))
        .collect();
    let them = if skipped.len() == 1 { "it" } else { "them" };
    let mut told = created.not_copied.clone();
    if !skipped.is_empty() {
        told.insert(
            0,
            format!("{}. Continued without {them}.", details.join("; ")),
        );
    }
    (!told.is_empty()).then(|| told.join(" "))
}

pub struct Create<'a> {
    pub plan: &'a Plan,
    pub branch: &'a str,
    /// Where the project folder's branch starts: the ref and its base ref.
    pub project_start: (&'a str, &'a str),
    pub base_branch: Option<&'a str>,
    pub start_from_origin: bool,
    pub commands: Permission<'a>,
    /// As soon as the folder is recorded, so a cancelled caller knows what to remove.
    pub on_claimed: &'a (dyn Fn(&TaskFolder, &str) + Sync),
    /// What is being made, how much of it is done, and how much there is.
    pub on_repository: &'a (dyn Fn(&str, usize, usize) + Sync),
    pub cancel: &'a Cancel,
}

#[derive(Debug, Clone)]
pub struct Created {
    pub task_folder: TaskFolder,
    pub branch: String,
    pub laid_out_by_project: bool,
    /// Repositories that already had the branch before the layout command ran.
    pub existing_branch_in: HashSet<String>,
    pub started_from_origin: bool,
    pub skipped: Vec<LeftOut>,
    /// Which files that `.worktreeinclude` names are missing, one text for each repository.
    pub not_copied: Vec<String>,
}

/// One checkout of a task folder, as removal and restoring see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub worktree_path: String,
    /// The checkout this is a worktree of.
    pub repository_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Teardown,
    Remove,
}

/// What may happen to a checkout that is about to go.
pub type Inspect = dyn Fn(&Checkout, Phase) -> Inspection + Sync;

#[derive(Debug, Clone, Default)]
pub struct Inspection {
    /// Why the checkout stays.
    pub keep: Option<String>,
    pub force: bool,
    pub allow_untracked: bool,
}

pub struct Remove<'a> {
    pub force: bool,
    /// Shrinks the record to what was kept; otherwise the folder can be restored.
    pub forget: bool,
    pub commands: Permission<'a>,
    pub delete_branch: Option<&'a str>,
    pub delete_branch_in: Option<&'a HashSet<String>>,
    /// Must leave files in place during [`Phase::Teardown`].
    pub inspect: Option<&'a Inspect>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Removal {
    pub removed: Vec<String>,
    /// Path and reason.
    pub kept: Vec<(String, String)>,
}

/// What the removal of a worktree takes away.
#[derive(Debug, Clone)]
pub struct Contents {
    /// Name and path of each checkout.
    pub checkouts: Vec<(String, String)>,
    /// Whether there are files outside of the checkouts that are nowhere else.
    pub own_files: Result<bool, String>,
}

type CheckUnused<'a> = Option<&'a dyn Fn() -> Result<(), TaskError>>;

/// A launch can retry an incomplete rollback, which keeps the same teardown and branch
/// ownership decisions.
#[derive(Clone)]
struct FailedCreation {
    layout_started: bool,
    had_branch: HashSet<String>,
}

fn exists(path: &str) -> bool {
    fs::metadata(path).is_ok()
}

fn is_link(path: &str) -> bool {
    fs::read_link(path).is_ok()
}

fn within(root: &str, path: &str) -> bool {
    paths::is_within(root, path)
}

fn same(a: &str, b: &str) -> bool {
    within(a, b) && within(b, a)
}

fn real(path: &str) -> String {
    // Touching a network path from Windows signs in to its host: those stay as written.
    if paths::is_network_path(path) {
        return path.to_owned();
    }
    paths::real_path(path).unwrap_or_else(|_| path.to_owned())
}

/// The nearest real ancestor plus what is missing, as Git and sandboxes resolve a path.
pub(crate) fn real_location(path: &str) -> String {
    match paths::real_path(path) {
        Ok(found) => found,
        Err(_) => {
            let parent = paths::parent(path);
            if parent == path {
                return path.to_owned();
            }
            paths::join(&real_location(&parent), paths::basename(path))
        }
    }
}

fn ancestors(path: &str) -> Vec<String> {
    let mut all = vec![path.to_owned()];
    let mut current = path.to_owned();
    loop {
        let parent = paths::parent(&current);
        if parent == current {
            return all;
        }
        all.push(parent.clone());
        current = parent;
    }
}

fn resolve(path: &str) -> String {
    paths::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// Git needs a gitfile or a `.git` folder with HEAD; tools can leave just `.git/info`.
fn is_repository(folder: &str) -> bool {
    let entry = paths::join(folder, ".git");
    match fs::metadata(&entry) {
        Ok(info) => !info.is_dir() || exists(&paths::join(&entry, "HEAD")),
        Err(_) => false,
    }
}

fn occupied(path: &str) -> bool {
    match fs::metadata(path) {
        Err(_) => false,
        Ok(info) if !info.is_dir() => true,
        Ok(_) => fs::read_dir(path).map_or(true, |mut entries| entries.next().is_some()),
    }
}

/// The repository that pins a submodule owns its checkout.
fn is_submodule(folder: &str) -> bool {
    let mut owner = paths::parent(folder);
    while paths::parent(&owner) != owner {
        if is_repository(&owner) {
            let declared =
                fs::read_to_string(paths::join(&owner, ".gitmodules")).unwrap_or_default();
            let Some(relative) = paths::relative_within(&owner, folder) else {
                return false;
            };
            let relative = relative.replace('\\', "/");
            return folders::gitmodules_paths(&declared).contains(&relative);
        }
        owner = paths::parent(&owner);
    }
    false
}

/// Where a folder's `.git` file points, or `None` when `.git` is a folder or absent.
fn git_dir_pointer(folder: &str) -> Option<String> {
    let pointer = fs::read_to_string(paths::join(folder, ".git")).ok()?;
    let target = pointer
        .strip_prefix("gitdir: ")?
        .trim_end_matches(['\r', '\n']);
    (!target.is_empty()).then(|| paths::resolve(&real(folder), target))
}

/// A repository that is itself a linked worktree registers worktrees under the Git dir it
/// shares.
fn common_git_dir(repository: &str) -> String {
    let Some(git_dir) = git_dir_pointer(repository) else {
        return paths::join(repository, ".git");
    };
    let common = fs::read_to_string(paths::join(&git_dir, "commondir")).unwrap_or_default();
    match common.trim() {
        "" => git_dir,
        common => paths::resolve(&git_dir, common),
    }
}

/// The checkout's own Git folder when it is a worktree linked to its repository.
pub(crate) fn linked_git_dir(checkout: &Checkout) -> Option<String> {
    let resolved = git_dir_pointer(&checkout.worktree_path)?;
    let real_resolved = real(&resolved);
    let worktrees = paths::join(
        &real(&common_git_dir(&checkout.repository_path)),
        "worktrees",
    );
    if !within(&worktrees, &real_resolved) {
        return None;
    }
    // Git registers one path per worktree: a copy of the checkout elsewhere points here too.
    let registered = fs::read_to_string(paths::join(&resolved, "gitdir")).ok()?;
    let registered = registered.trim();
    (!registered.is_empty()
        && same(
            &real(&paths::parent(&paths::resolve(&real_resolved, registered))),
            &real(&checkout.worktree_path),
        ))
    .then_some(resolved)
}

fn mapped(folder: &TaskFolder, source: &str) -> String {
    match paths::relative_within(&folder.anchor, source) {
        Some(relative) if !relative.is_empty() => paths::resolve(&folder.root, &relative),
        _ => folder.root.clone(),
    }
}

fn depth(path: &str) -> usize {
    std::path::Path::new(path).components().count()
}

/// The folder a task folder mirrors, and the repositories that share no root with it.
fn layout_anchor(project_root: &str, repositories: &[&str]) -> (String, HashSet<String>) {
    let mut anchor = project_root.to_owned();
    let mut unreachable = HashSet::new();
    'repositories: for &repository in repositories {
        let mut shared = anchor.clone();
        while !within(&shared, repository) {
            let parent = paths::parent(&shared);
            // Two Windows drives meet nowhere.
            if parent == shared {
                unreachable.insert(repository.to_owned());
                continue 'repositories;
            }
            shared = parent;
        }
        anchor = shared;
    }
    (anchor, unreachable)
}

fn normalize_base_branch(base: Option<&str>) -> Option<String> {
    let base = base?.trim_matches(|c: char| c.is_ascii_whitespace());
    (!base.is_empty() && base != "HEAD").then(|| base.to_owned())
}

fn is_hex_token(token: &str) -> bool {
    token.len() == 8
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_temporary_branch(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    name.strip_prefix("vanish")
        .and_then(|rest| rest.strip_prefix(['-', '/']))
        .is_some_and(is_hex_token)
}

/// An existing `vanish` branch blocks nested refs.
fn flatten_temporary_branch(name: &str) -> String {
    let normalized = name.trim().to_lowercase();
    let start = normalized.find(['-', '/']).map_or(0, |at| at + 1);
    let token: String = normalized[start..].chars().take(8).collect();
    format!("vanish-{token}")
}

/// Git stores branches as files, so a name also collides with one it nests under or holds.
fn collides(existing: &str, candidate: &str) -> bool {
    let under = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'));
    existing == candidate || under(existing, candidate) || under(candidate, existing)
}

/// Loose refs are files: on a case-insensitive disk names differing in case collide.
fn nests_under_any(branch: &str, names: &[Vec<String>]) -> bool {
    let key = branch.to_lowercase();
    names.iter().flatten().any(|existing| {
        key.strip_prefix(&existing.to_lowercase())
            .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn free_branch_name(branch: &str, names: &[Vec<String>]) -> String {
    // A branch named like a parent path blocks every suffix beneath it.
    let desired = if nests_under_any(branch, names) {
        branch.replace('/', "-")
    } else {
        branch.to_owned()
    };
    let base = desired.to_lowercase();
    let taken: HashSet<String> = names.iter().flatten().map(|n| n.to_lowercase()).collect();
    let parents: HashSet<&str> = taken
        .iter()
        .filter(|name| name.starts_with(&base))
        .filter_map(|name| {
            name[base.len()..]
                .find('/')
                .map(|at| &name[..base.len() + at])
        })
        .collect();
    let mut candidate = base.clone();
    let mut suffix = 1_u32;
    while taken.contains(&candidate) || parents.contains(candidate.as_str()) {
        suffix += 1;
        candidate = format!("{base}-{suffix}");
    }
    format!("{desired}{}", &candidate[base.len()..])
}

#[cfg(windows)]
fn symlink(target: &str, link: &str) -> io::Result<()> {
    if fs::metadata(target).is_ok_and(|info| info.is_dir()) {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

#[cfg(unix)]
fn symlink(target: &str, link: &str) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Removes a link itself, never what it leads to.
fn remove_link(path: &str) -> io::Result<()> {
    fs::remove_file(path).or_else(|first| fs::remove_dir(path).map_err(|_| first))
}

/// Stands in for a folder that is no repository: entries link to the originals, except the
/// folders leading to a tracked repository, which are real so a worktree can sit in them.
fn link_folder(source: &str, target: &str, tracked: &[String]) -> io::Result<()> {
    fs::create_dir_all(target)?;
    for entry in fs::read_dir(source)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        let entry = paths::join(source, &name);
        let link = paths::join(target, &name);
        if name == ".git" || tracked.iter().any(|t| same(t, &entry)) || exists(&link) {
            continue;
        }
        if tracked.iter().any(|repository| within(&entry, repository)) {
            link_folder(&entry, &link, tracked)?;
        } else {
            symlink(&entry, &link)?;
        }
    }
    Ok(())
}

/// Makes room for a worktree at `relative` inside a linked folder. Anything there that was
/// not linked stays, and the answer is `false`.
fn open_linked_path(source: &str, target: &str, relative: &str) -> io::Result<bool> {
    let destination = paths::resolve(source, relative);
    let segments: Vec<&str> = relative.split(['/', '\\']).collect();
    let (mut source, mut target) = (source.to_owned(), target.to_owned());
    for (index, segment) in segments.iter().enumerate() {
        source = paths::join(&source, segment);
        target = paths::join(&target, segment);
        let last = index + 1 == segments.len();
        if let Ok(link) = fs::read_link(&target) {
            let link = paths::resolve(&paths::parent(&target), &paths::text(&link));
            if !same(&link, &source) {
                return Ok(false);
            }
            remove_link(&target)?;
            if !last {
                link_folder(&source, &target, std::slice::from_ref(&destination))?;
            }
        } else if !last {
            fs::create_dir_all(&target)?;
        }
    }
    Ok(true)
}

/// Unlinks links and removes the folders that leaves empty; files and checkouts stay.
/// With `dry`, only answers whether nothing would be left.
fn remove_links(path: &str, dry: bool) -> io::Result<bool> {
    if is_link(path) {
        if !dry {
            remove_link(path)?;
        }
        return Ok(true);
    }
    if !exists(path) {
        return Ok(true);
    }
    if !fs::metadata(path)?.is_dir() || is_repository(path) {
        return Ok(false);
    }
    let mut empty = true;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let child = paths::join(path, &entry.file_name().to_string_lossy());
        if entry.file_type()?.is_file() || !remove_links(&child, dry)? {
            empty = false;
            if dry {
                break;
            }
        }
    }
    Ok(empty && (dry || fs::remove_dir(path).is_ok()))
}

/// Whether there are files in `path` that are neither linked nor in one of `checkouts`.
fn holds_files(path: &str, checkouts: &[(String, String)]) -> io::Result<bool> {
    if is_link(path) || checkouts.iter().any(|(_, checkout)| same(checkout, path)) {
        return Ok(false);
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let child = paths::join(path, &entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        if kind.is_file() || (kind.is_dir() && holds_files(&child, checkouts)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Runs `work` for every item, a few at a time, answering in the items' order.
fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let mut results = Vec::with_capacity(items.len());
    for chunk in items.chunks(REPOSITORY_CONCURRENCY) {
        std::thread::scope(|scope| {
            let running: Vec<_> = chunk
                .iter()
                .map(|item| {
                    (
                        item,
                        std::thread::Builder::new().spawn_scoped(scope, || work(item)),
                    )
                })
                .collect();
            for (item, handle) in running {
                results.push(match handle {
                    Ok(handle) => handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                    // No thread to be had: do it here.
                    Err(_) => work(item),
                });
            }
        });
    }
    results
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct TaskFolders {
    git: Arc<dyn Worktrees>,
    host: Arc<dyn TaskHost>,
    leases: Leases,
    home: String,
    /// One layout command at a time per project: they share the project folder.
    layouts: Turns,
    /// One rename at a time per repository: parallel launches can pick the same name.
    renames: Turns,
    failed: Mutex<HashMap<String, FailedCreation>>,
}

impl TaskFolders {
    #[must_use]
    pub fn new(
        git: Arc<dyn Worktrees>,
        host: Arc<dyn TaskHost>,
        leases: Leases,
        home: String,
    ) -> Self {
        Self {
            git,
            host,
            leases,
            home,
            layouts: Turns::default(),
            renames: Turns::default(),
            failed: Mutex::default(),
        }
    }

    /// The task folder that is, or contains, `target`.
    pub fn find(&self, target: &str) -> Result<Option<TaskFolder>, TaskError> {
        if !paths::is_absolute(target) {
            return Ok(None);
        }
        let named = resolve(target);
        let mut candidates = ancestors(&named);
        for candidate in ancestors(&real_location(&named)) {
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
        self.host
            .find_task_folder(&candidates)
            .map_err(failed(Operation::Read, "Could not read task folders"))
    }

    fn require(&self, operation: Operation, target: &str) -> Result<TaskFolder, TaskError> {
        self.find(target)?.ok_or_else(|| {
            error(
                operation,
                format!("\"{target}\" is not inside a task folder."),
            )
        })
    }

    fn put(&self, folder: &TaskFolder) -> Result<(), TaskError> {
        self.host
            .put_task_folder(folder, &real_location(&folder.root))
            .map_err(failed(
                Operation::Create,
                "Could not record the task folder",
            ))
    }

    fn project(&self, operation: Operation, id: &ProjectId) -> Result<Project, TaskError> {
        self.host
            .project(id)
            .map_err(failed(operation, "Could not read the project"))?
            .ok_or_else(|| error(operation, format!("Project {id} was not found.")))
    }

    fn tracked_folders(&self, project: &Project) -> Vec<ProjectTrackedFolder> {
        folders::merge(
            folders::discover(&project.workspace_root, &self.home),
            &project.tracked_folders,
        )
    }

    pub fn plan(
        &self,
        project_id: &ProjectId,
        requested: Option<&[String]>,
        uncapped: bool,
        discovered_optional: bool,
    ) -> Result<Option<Plan>, TaskError> {
        let project = self.project(Operation::Plan, project_id)?;
        let project_root = resolve(&project.workspace_root);
        struct Found {
            folder: ProjectTrackedFolder,
            git: bool,
            submodule: bool,
        }
        let classified: Vec<Found> = self
            .tracked_folders(&project)
            .into_iter()
            .map(|mut folder| {
                folder.path = resolve(&folder.path);
                Found {
                    git: is_repository(&folder.path),
                    submodule: is_submodule(&folder.path),
                    folder,
                }
            })
            .collect();
        let tracked: Vec<&Found> = classified
            .iter()
            .filter(|f| f.git && !f.submodule && !same(&f.folder.path, &project_root))
            .collect();
        let layout = project::load(&project_root).and_then(|file| file.worktree_layout);
        // A project that lays its own folder out gets one even with nothing else to check out.
        if tracked.is_empty() && requested.is_none_or(<[String]>::is_empty) && layout.is_none() {
            return Ok(None);
        }
        let tracked_paths: Vec<&str> = tracked.iter().map(|f| f.folder.path.as_str()).collect();
        // A repository on another drive has no place in the folder; only choosing it fails.
        let (anchor, unreachable) = layout_anchor(&project_root, &tracked_paths);
        let reachable: Vec<&ProjectTrackedFolder> = tracked
            .iter()
            .map(|f| &f.folder)
            .filter(|folder| !unreachable.contains(&folder.path))
            .collect();
        // A repository with no commit yet has nothing to branch from.
        let with_commits = |candidates: &[&ProjectTrackedFolder]| -> Vec<ProjectTrackedFolder> {
            let born = in_parallel(candidates, |folder| {
                self.git.has_commit(&folder.path, "HEAD").unwrap_or(true)
            });
            candidates
                .iter()
                .zip(born)
                .filter(|(_, born)| *born)
                .map(|(folder, _)| (*folder).clone())
                .collect()
        };
        let mut optional = Vec::new();
        let repositories = match requested {
            None => {
                let eligible = with_commits(&reachable);
                let chosen = if uncapped || eligible.len() <= DEFAULT_REPOSITORIES_MAX {
                    eligible
                } else {
                    Vec::new()
                };
                // Every repository the scan reports inside the project is one nobody chose.
                optional = chosen
                    .iter()
                    .filter(|folder| folder.discovered == Some(true))
                    .map(|folder| folder.path.clone())
                    .collect();
                chosen
            }
            Some(requested) => {
                let mut selected: Vec<&ProjectTrackedFolder> = Vec::new();
                for wanted in requested {
                    let path = resolve(wanted);
                    let found = classified.iter().find(|f| same(&f.folder.path, &path));
                    // A submodule comes with its repository's worktree.
                    if found.is_some_and(|f| f.submodule) {
                        continue;
                    }
                    let Some(found) =
                        found.filter(|f| f.git && !same(&f.folder.path, &project_root))
                    else {
                        let detail = if found.is_none() {
                            format!(
                                "\"{wanted}\" is not a tracked folder of project \"{}\".",
                                project.title
                            )
                        } else {
                            format!(
                                "\"{wanted}\" is not a Git repository, so it cannot get a worktree."
                            )
                        };
                        return Err(error(Operation::Plan, detail));
                    };
                    if unreachable.contains(&found.folder.path) {
                        return Err(error(
                            Operation::Plan,
                            format!(
                                "\"{}\" shares no common root with the project folder {project_root}, so the two cannot be laid out in one worktree folder.",
                                found.folder.path
                            ),
                        ));
                    }
                    if !selected.iter().any(|f| f.path == found.folder.path) {
                        selected.push(&found.folder);
                    }
                }
                let chosen = with_commits(&selected);
                if discovered_optional {
                    optional = chosen
                        .iter()
                        .filter(|folder| folder.discovered == Some(true))
                        .map(|folder| folder.path.clone())
                        .collect();
                }
                chosen
            }
        };
        Ok(Some(Plan {
            project_id: project.id.clone(),
            project_is_repository: is_repository(&project_root),
            anchor,
            repositories: repositories
                .into_iter()
                .map(|folder| ProjectTrackedFolder {
                    discovered: None,
                    ..folder
                })
                .collect(),
            optional_repositories: optional,
            tracked_repositories: reachable.iter().map(|f| f.path.clone()).collect(),
            lays_out_folder: layout.is_some(),
            project_root,
        }))
    }

    /// The project's command for `kind` as its file holds it now: its text when cleared to
    /// run, or why it stays unrun. `None` when the project declares none.
    fn layout_command(
        &self,
        project_id: &ProjectId,
        project_root: &str,
        kind: Kind,
        commands: Permission<'_>,
    ) -> Option<Result<String, String>> {
        let layout = project::load(project_root)?.worktree_layout?;
        let text = match kind {
            Kind::Create => layout.create,
            Kind::Remove => layout.remove?,
        };
        Some(match commands() {
            ProjectCommands::AgentBelowFullAccess => {
                Err("which an agent can only have run from a thread in Full access. Switch the calling thread to Full access, or start the worktree thread yourself.".to_owned())
            }
            ProjectCommands::Permitted => {
                if self.is_approved(project_id, kind, &text) {
                    Ok(text)
                } else {
                    Err("which nobody has approved as it is written now. Review and approve it in the app, under Worktree commands in the project's settings or when starting a worktree thread there.".to_owned())
                }
            }
        })
    }

    fn is_approved(&self, project_id: &ProjectId, kind: Kind, command: &str) -> bool {
        match self.host.approved_command_hash(project_id, kind) {
            Ok(hash) => hash.is_some_and(|hash| hash == command_hash(command)),
            // An approval that cannot be read is not one.
            Err(cause) => {
                tracing::warn!(cause, "could not read the layout command approvals");
                false
            }
        }
    }

    /// The project's layout commands as `vanish.json` holds them now, and which are approved.
    pub fn layout_commands(
        &self,
        project_id: &ProjectId,
    ) -> Result<Vec<WorktreeLayoutCommand>, TaskError> {
        let project = self.project(Operation::Read, project_id)?;
        let Some(layout) =
            project::load(&resolve(&project.workspace_root)).and_then(|file| file.worktree_layout)
        else {
            return Ok(Vec::new());
        };
        Ok([
            (Kind::Create, Some(layout.create)),
            (Kind::Remove, layout.remove),
        ]
        .into_iter()
        .filter_map(|(kind, command)| {
            let command = command?;
            Some(WorktreeLayoutCommand {
                approved: self.is_approved(project_id, kind, &command),
                kind,
                command,
            })
        })
        .collect())
    }

    /// Runs a cleared command when its turn comes, checked again at that moment. `before`
    /// answers whether it is still wanted.
    #[allow(clippy::too_many_arguments)]
    fn run_layout(
        &self,
        operation: Operation,
        kind: Kind,
        text: &str,
        folder: &TaskFolder,
        branch: &str,
        base: Option<&str>,
        repositories: &[String],
        commands: Permission<'_>,
        cancel: &Cancel,
        before: impl FnOnce() -> Result<bool, TaskError>,
    ) -> Result<(), TaskError> {
        let _turn = self.layouts.wait(&folder.project_root);
        if !before()? {
            return Ok(());
        }
        let now = self.layout_command(&folder.project_id, &folder.project_root, kind, commands);
        if now.as_ref() != Some(&Ok(text.to_owned())) {
            let why = match now {
                Some(Err(refusal)) => refusal,
                _ => "which changed while this request waited for its turn. Try again.".to_owned(),
            };
            return Err(error(operation, refused(&why)));
        }
        let env = [
            ("VANISH_PROJECT_ROOT", folder.project_root.clone()),
            ("VANISH_WORKTREE_ROOT", folder.root.clone()),
            ("VANISH_WORKTREE_PROJECT_PATH", folder.project_path.clone()),
            ("VANISH_WORKTREE_BRANCH", branch.to_owned()),
            ("VANISH_WORKTREE_BASE", base.unwrap_or_default().to_owned()),
            ("VANISH_WORKTREE_REPOSITORIES", repositories.join("\n")),
        ];
        self.host
            .run_layout_command(&folder.project_root, text, &env, cancel)
            .map_err(failed(
                operation,
                "The project's worktree layout command failed",
            ))
    }

    fn branch_names(&self, cwds: &[String]) -> Result<Vec<Vec<String>>, TaskError> {
        in_parallel(cwds, |cwd| self.git.local_branches(cwd))
            .into_iter()
            .collect::<Result<_, _>>()
            .map_err(failed(Operation::Create, "Could not list branches"))
    }

    /// Where a repository's branch starts: `base` when it has it, else its default branch;
    /// the remote commit of either when starting from origin.
    fn repository_start(
        &self,
        cwd: &str,
        from_origin: bool,
        base: Option<&str>,
    ) -> Result<(String, String), Failure> {
        let start_at = |branch: Option<&str>| -> Result<Option<(String, String)>, Failure> {
            // As a name, `HEAD` would match `origin/HEAD`.
            let Some(branch) = branch.filter(|b| !b.is_empty() && *b != "HEAD") else {
                return Ok(None);
            };
            let local_ref = format!("refs/heads/{branch}");
            let local = self.git.has_commit(cwd, &local_ref)?;
            if !local && !self.git.remote_branch_exists(cwd, "origin", branch)? {
                return Ok(None);
            }
            if from_origin && (local || self.git.remote_exists(cwd, "origin")?) {
                let from = (!local).then_some(("origin", branch));
                if let Some((commit, remote)) = self.git.fetch_base_commit(cwd, branch, from)? {
                    return Ok(Some((commit, format!("refs/remotes/{remote}"))));
                }
            }
            let name = if local {
                local_ref
            } else {
                format!("refs/remotes/origin/{branch}")
            };
            Ok(Some((name.clone(), name)))
        };
        let wanted = base.map(|base| {
            ["refs/heads/", "refs/remotes/origin/", "origin/"]
                .iter()
                .find_map(|prefix| base.strip_prefix(prefix))
                .unwrap_or(base)
        });
        if let Some(found) = start_at(wanted)? {
            return Ok(found);
        }
        let default = self
            .git
            .default_branch(cwd, "origin")
            .or_else(|| self.git.current_branch(cwd));
        Ok(start_at(default.as_deref())?.unwrap_or_else(|| ("HEAD".to_owned(), "HEAD".to_owned())))
    }

    fn allocate_root(&self, plan: &Plan, branch: &str) -> Result<String, TaskError> {
        let Some(parent) = self.host.worktrees_directory() else {
            return Err(error(
                Operation::Create,
                "The worktree location must be an absolute folder on this machine, not a drive root. Change it in Settings → Worktrees.",
            ));
        };
        let hash = hex(&Sha256::digest(
            format!("{}\0{}\0{branch}", plan.project_id, plan.anchor).as_bytes(),
        ));
        // Bounded in bytes, leaving room for files under Windows' path limit.
        let mut prefix = String::new();
        for character in branch.replace('/', "-").chars() {
            if prefix.len() + character.len_utf8() > 23 {
                break;
            }
            prefix.push(character);
        }
        let name = match paths::basename(&plan.anchor) {
            "" => "workspace",
            name => name,
        };
        let base = paths::join(
            &paths::join(&parent, name),
            &format!("{prefix}-{}", &hash[..16]),
        );
        let cannot = failed::<io::Error>(Operation::Create, "Could not create the worktree folder");
        if let Err(cause) = fs::create_dir_all(paths::parent(&base)) {
            return Err(cannot(cause));
        }
        // Made here, not just found free: two creations on one branch must not share it.
        for suffix in 1_u32.. {
            let root = if suffix == 1 {
                base.clone()
            } else {
                format!("{base}-{suffix}")
            };
            match fs::create_dir(&root) {
                Ok(()) => return Ok(root),
                Err(cause) if cause.kind() == io::ErrorKind::AlreadyExists => {}
                Err(cause) => return Err(cannot(cause)),
            }
        }
        Err(error(
            Operation::Create,
            "Could not create the worktree folder.",
        ))
    }

    /// Creates the folder and every worktree on one branch name. A failure or a cancellation
    /// removes what this call created.
    pub fn create(&self, input: &Create<'_>) -> Result<Created, TaskError> {
        let plan = input.plan;
        let repository_paths: Vec<String> =
            plan.repositories.iter().map(|r| r.path.clone()).collect();
        let names = self.branch_names(&repository_paths)?;
        let project_names = if plan.project_is_repository {
            self.branch_names(std::slice::from_ref(&plan.project_root))?
                .pop()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut all_names = names.clone();
        all_names.push(project_names.clone());
        // A temporary name nests under its prefix, which a repository may hold as a branch.
        let requested =
            if is_temporary_branch(input.branch) && nests_under_any(input.branch, &all_names) {
                flatten_temporary_branch(input.branch)
            } else {
                input.branch.to_owned()
            };
        // A name the project folder already has is Git's to refuse.
        let branch = if project_names.iter().any(|n| collides(n, &requested)) {
            requested
        } else {
            free_branch_name(&requested, &all_names)
        };
        let root = self.allocate_root(plan, &branch)?;
        lock(&self.failed).remove(&root);
        let base_branch = normalize_base_branch(input.base_branch);
        let project_path = match paths::relative_within(&plan.anchor, &plan.project_root) {
            Some(relative) if !relative.is_empty() => paths::resolve(&root, &relative),
            _ => root.clone(),
        };
        let empty = TaskFolder {
            root,
            project_id: plan.project_id.clone(),
            project_root: plan.project_root.clone(),
            anchor: plan.anchor.clone(),
            project_path,
            project_is_worktree: plan.project_is_repository,
            repositories: Vec::new(),
            base_branch,
        };
        let mut checked_out_from = Vec::new();
        if plan.project_is_repository {
            checked_out_from.push(plan.project_root.clone());
        }
        checked_out_from.extend(plan.tracked_repositories.iter().cloned());
        // Where this attempt may make the branch: none of them had it when listed.
        let mut missing_in: HashSet<String> = repository_paths
            .iter()
            .zip(&names)
            .filter(|(_, names)| !names.contains(&branch))
            .map(|(path, _)| path.clone())
            .collect();
        if plan.project_is_repository && !project_names.contains(&branch) {
            missing_in.insert(plan.project_root.clone());
        }
        let mut attempt = Attempt {
            input,
            branch,
            missing_in,
            checked_out_from,
            created: Mutex::default(),
            made_in: Mutex::default(),
            had_branch: HashSet::new(),
            layout_started: false,
            not_copied: Mutex::default(),
        };
        let built = self.build(&empty, &mut attempt);
        built.inspect_err(|_| self.roll_back(&empty, &attempt))
    }

    fn roll_back(&self, empty: &TaskFolder, attempt: &Attempt<'_>) {
        let current = attempt.folder(empty);
        lock(&self.failed).insert(
            current.root.clone(),
            FailedCreation {
                layout_started: attempt.layout_started,
                had_branch: attempt.had_branch.clone(),
            },
        );
        // Recorded first: a checkout that cannot be removed must still be known afterwards.
        if let Err(cause) = self.put(&current) {
            tracing::warn!(%cause, root = current.root, "a failed task folder was not recorded");
        }
        let removal = self.remove_locked(
            &current,
            &Remove {
                force: true,
                forget: true,
                commands: attempt.input.commands,
                delete_branch: Some(&attempt.branch),
                delete_branch_in: None,
                inspect: None,
            },
            None,
        );
        match removal {
            Ok(removal) if removal.kept.is_empty() => {}
            outcome => tracing::warn!(
                ?outcome,
                root = current.root,
                "a failed task folder was not fully removed"
            ),
        }
        // Only after a layout command: a prune can delete the folder of a concurrent
        // `git worktree add` before Git locks it.
        if attempt.layout_started {
            in_parallel(&attempt.checked_out_from, |cwd| {
                if let Err(cause) = self.git.prune_worktrees(cwd) {
                    tracing::warn!(detail = cause.detail, cwd, "could not prune worktrees");
                }
            });
        }
        let made_in: Vec<String> = lock(&attempt.made_in).iter().cloned().collect();
        // Most went with their checkout.
        in_parallel(&made_in, |cwd| {
            let _ = self.git.delete_branch(cwd, &attempt.branch);
        });
    }

    fn build(&self, empty: &TaskFolder, attempt: &mut Attempt<'_>) -> Result<Created, TaskError> {
        let input = attempt.input;
        let plan = input.plan;
        let cancelled = || {
            if input.cancel.is_cancelled() {
                Err(error(
                    Operation::Create,
                    "Creating the worktrees was cancelled.",
                ))
            } else {
                Ok(())
            }
        };
        fs::create_dir_all(&empty.root)
            .map_err(failed(Operation::Create, "Could not create the worktrees"))?;
        // Recorded before any checkout, so an interrupted creation is still found.
        self.put(empty)?;
        (input.on_claimed)(empty, &attempt.branch);
        cancelled()?;
        match self.layout_command(
            &plan.project_id,
            &plan.project_root,
            Kind::Create,
            input.commands,
        ) {
            Some(Err(refusal)) => return Err(error(Operation::Create, refused(&refusal))),
            Some(Ok(text)) => return self.build_by_layout(empty, &text, attempt),
            None => {}
        }
        if plan.project_is_repository {
            fs::create_dir_all(paths::parent(&empty.project_path))
                .map_err(failed(Operation::Create, "Could not create the worktrees"))?;
            let outcome = self.git.create_worktree(
                &NewWorktree {
                    repository: &plan.project_root,
                    ref_name: input.project_start.0,
                    new_ref_name: Some(&attempt.branch),
                    base_ref_name: Some(input.project_start.1),
                    path: &empty.project_path,
                },
                input.cancel,
                &mut |claimed| attempt.files(paths::basename(&plan.project_root), claimed),
            );
            attempt.record(&plan.project_root, outcome.as_ref().err());
            outcome.map_err(failed(Operation::Create, "Could not create the worktrees"))?;
        } else {
            link_folder(
                &plan.project_root,
                &empty.project_path,
                &plan.tracked_repositories,
            )
            .map_err(failed(Operation::Create, "Could not create the worktrees"))?;
        }
        let finished = Mutex::new(0_usize);
        let started_from_origin = Mutex::new(false);
        // What the project put at a skipped path also stands for the repositories inside.
        let mut skipped: Vec<String> = Vec::new();
        let mut left_out: Vec<LeftOut> = Vec::new();
        // A repository inside another waits for the one that holds it.
        let mut levels: BTreeMap<usize, Vec<&ProjectTrackedFolder>> = BTreeMap::new();
        for repository in &plan.repositories {
            let holders = plan
                .repositories
                .iter()
                .filter(|other| {
                    other.path != repository.path && within(&other.path, &repository.path)
                })
                .count();
            levels.entry(holders).or_default().push(repository);
        }
        for level in levels.values() {
            cancelled()?;
            let outcomes = in_parallel(level, |repository| {
                let outcome = if skipped.iter().any(|outer| within(outer, &repository.path)) {
                    Ok(false)
                } else {
                    self.create_repository(empty, repository, attempt, &started_from_origin)
                };
                match &outcome {
                    // A failed checkout removes its own folder; one that went is not ours.
                    Err(_) => {
                        if !occupied(&mapped(empty, &repository.path)) {
                            lock(&attempt.created).retain(|r| r.repository_path != repository.path);
                        }
                    }
                    Ok(_) => {
                        let mut finished = lock(&finished);
                        *finished += 1;
                        (input.on_repository)(&repository.name, *finished, plan.repositories.len());
                    }
                }
                outcome
            });
            // A found repository that failed alone and left no checkout is left out.
            let mut failure = None;
            let mut leavable = Vec::new();
            for (repository, outcome) in level.iter().zip(outcomes) {
                match outcome {
                    Ok(true) => {}
                    Ok(false) => skipped.push(repository.path.clone()),
                    Err(cause) => {
                        let detail = format!(
                            "Could not create the {} worktree: {}",
                            repository.name, cause.detail
                        );
                        if plan.optional_repositories.contains(&repository.path)
                            && !input.cancel.is_cancelled()
                            && !occupied(&mapped(empty, &repository.path))
                        {
                            leavable.push((repository, detail));
                        } else {
                            failure.get_or_insert(detail);
                        }
                    }
                }
            }
            if let Some(detail) = failure {
                return Err(error(Operation::Create, detail));
            }
            for (repository, detail) in leavable {
                // A branch the failed checkout may have made stays: Git does not say whether
                // this attempt made it.
                lock(&attempt.made_in).remove(&repository.path);
                tracing::warn!(
                    root = empty.root,
                    repository = repository.path,
                    detail,
                    "left a repository out of a task folder"
                );
                left_out.push(LeftOut {
                    name: repository.name.clone(),
                    path: repository.path.clone(),
                    detail,
                });
            }
        }
        cancelled()?;
        let task_folder = attempt.folder(empty);
        // A plain folder holds nothing of its own: with no repository it is no worktree.
        if !plan.project_is_repository
            && task_folder.repositories.is_empty()
            && let Some(first) = left_out.first()
        {
            return Err(error(Operation::Create, first.detail.clone()));
        }
        self.put(&task_folder)?;
        let started_from_origin = *lock(&started_from_origin);
        Ok(Created {
            task_folder,
            branch: attempt.branch.clone(),
            laid_out_by_project: false,
            existing_branch_in: HashSet::new(),
            started_from_origin,
            skipped: left_out,
            not_copied: std::mem::take(&mut *lock(&attempt.not_copied)),
        })
    }

    /// Whether a worktree was made; `false` when something already stands there.
    fn create_repository(
        &self,
        folder: &TaskFolder,
        repository: &ProjectTrackedFolder,
        attempt: &Attempt<'_>,
        from_origin: &Mutex<bool>,
    ) -> Result<bool, Failure> {
        let path = mapped(folder, &repository.path);
        // The project's own checkout (a hook, say) may provide it. A link counts even to an
        // empty folder: Git would write the worktree through it.
        if is_link(&path) || occupied(&path) {
            return Ok(false);
        }
        fs::create_dir_all(paths::parent(&path))?;
        let input = attempt.input;
        let (ref_name, base_ref) = self.repository_start(
            &repository.path,
            input.start_from_origin,
            folder.base_branch.as_deref(),
        )?;
        let mut made_branch = false;
        let outcome = self.git.create_worktree(
            &NewWorktree {
                repository: &repository.path,
                ref_name: &ref_name,
                new_ref_name: Some(&attempt.branch),
                base_ref_name: Some(&base_ref),
                path: &path,
            },
            input.cancel,
            &mut |claimed| match claimed {
                Claimed::Files(..) | Claimed::NotCopied(_) => {
                    attempt.files(&repository.name, claimed);
                }
                Claimed::Branch => made_branch = true,
                Claimed::Worktree => lock(&attempt.created).push(TaskFolderRepository {
                    repository_path: repository.path.clone(),
                    worktree_path: path.clone(),
                    name: repository.name.clone(),
                }),
            },
        );
        // A cancel may land before Git tried the branch, which another process could make.
        if outcome.is_ok() || !input.cancel.is_cancelled() || made_branch {
            attempt.record(&repository.path, outcome.as_ref().err());
        }
        if let Err(cause) = outcome {
            // Git keeps a worktree whose post-checkout hook failed.
            if occupied(&path)
                && let Err(removal) = self
                    .git
                    .remove_worktree(&repository.path, &path, true, false)
            {
                tracing::warn!(
                    detail = removal.detail,
                    path,
                    "could not remove a failed worktree"
                );
            }
            return Err(cause);
        }
        {
            let mut created = lock(&attempt.created);
            if !created.iter().any(|r| r.repository_path == repository.path) {
                created.push(TaskFolderRepository {
                    repository_path: repository.path.clone(),
                    worktree_path: path,
                    name: repository.name.clone(),
                });
            }
        }
        if ref_name != base_ref {
            *lock(from_origin) = true;
        }
        Ok(true)
    }

    fn build_by_layout(
        &self,
        empty: &TaskFolder,
        text: &str,
        attempt: &mut Attempt<'_>,
    ) -> Result<Created, TaskError> {
        let input = attempt.input;
        let plan = input.plan;
        let repositories: Vec<String> = plan.repositories.iter().map(|r| r.path.clone()).collect();
        let branch = attempt.branch.clone();
        let ran = self.run_layout(
            Operation::Create,
            Kind::Create,
            text,
            empty,
            &branch,
            empty.base_branch.as_deref(),
            &repositories,
            input.commands,
            input.cancel,
            // Listed only now: a branch that appeared during the wait is not ours to delete.
            || {
                let before = self.branch_names(&attempt.checked_out_from)?;
                for (path, names) in attempt.checked_out_from.iter().zip(before) {
                    if names.contains(&branch) {
                        attempt.had_branch.insert(path.clone());
                    }
                }
                let mut made_in = lock(&attempt.made_in);
                *made_in = attempt
                    .checked_out_from
                    .iter()
                    .filter(|path| !attempt.had_branch.contains(*path))
                    .cloned()
                    .collect();
                attempt.layout_started = true;
                Ok(true)
            },
        );
        // Whatever the command checked out where a repository belongs is the thread's, even
        // when it failed, so the rollback removes it.
        let mut refusals = Vec::new();
        for repository in &plan.tracked_repositories {
            let checkout = Checkout {
                repository_path: repository.clone(),
                worktree_path: mapped(empty, repository),
            };
            if !is_repository(&checkout.worktree_path) {
                continue;
            }
            match self.unadoptable(&checkout, &branch) {
                None => lock(&attempt.created).push(TaskFolderRepository {
                    repository_path: checkout.repository_path,
                    worktree_path: checkout.worktree_path,
                    name: paths::basename(repository).to_owned(),
                }),
                Some(reason) => refusals.push(reason),
            }
        }
        ran?;
        if !exists(&empty.project_path) {
            return Err(error(
                Operation::Create,
                format!(
                    "The project's worktree layout command left no folder at {}.",
                    empty.project_path
                ),
            ));
        }
        let project_is_worktree = plan.project_is_repository && is_repository(&empty.project_path);
        if project_is_worktree {
            let checkout = Checkout {
                repository_path: plan.project_root.clone(),
                worktree_path: empty.project_path.clone(),
            };
            refusals.extend(self.unadoptable(&checkout, &branch));
        }
        if !refusals.is_empty() {
            return Err(error(
                Operation::Create,
                format!(
                    "The project's worktree layout command must make each checkout with git worktree add on the thread's branch: {}.",
                    refusals.join("; ")
                ),
            ));
        }
        let task_folder = TaskFolder {
            project_is_worktree,
            ..attempt.folder(empty)
        };
        self.put(&task_folder)?;
        Ok(Created {
            task_folder,
            branch,
            laid_out_by_project: true,
            existing_branch_in: attempt.had_branch.clone(),
            started_from_origin: false,
            skipped: Vec::new(),
            not_copied: Vec::new(),
        })
    }

    /// Why a checkout a layout command left cannot be removed, restored and renamed here.
    fn unadoptable(&self, checkout: &Checkout, branch: &str) -> Option<String> {
        if linked_git_dir(checkout).is_none() {
            return Some(format!(
                "{} is not a Git worktree of {}",
                checkout.worktree_path, checkout.repository_path
            ));
        }
        (self.git.current_branch(&checkout.worktree_path).as_deref() != Some(branch))
            .then(|| format!("{} is not on the branch {branch}", checkout.worktree_path))
    }

    /// Removes nested checkouts before their parents.
    pub fn remove(&self, root: &str, options: &Remove<'_>) -> Result<Removal, TaskError> {
        match self.find(root)? {
            Some(folder) if folder.root == root => self.remove_locked(&folder, options, None),
            _ => Ok(Removal::default()),
        }
    }

    fn remove_locked(
        &self,
        folder: &TaskFolder,
        options: &Remove<'_>,
        check_unused: CheckUnused<'_>,
    ) -> Result<Removal, TaskError> {
        let failed_creation = lock(&self.failed).get(&folder.root).cloned();
        let laid_out = failed_creation.as_ref().is_none_or(|f| f.layout_started);
        let keep_branch_in = failed_creation.map(|f| f.had_branch).unwrap_or_default();
        let mut removal = Removal::default();
        let inspect = |checkout: &Checkout, phase| {
            options.inspect.map_or(
                Inspection {
                    keep: None,
                    force: options.force,
                    allow_untracked: false,
                },
                |inspect| inspect(checkout, phase),
            )
        };
        let project_checkout = Checkout {
            worktree_path: folder.project_path.clone(),
            repository_path: folder.project_root.clone(),
        };
        // The project's own teardown goes first, and only when every checkout may go: the
        // command cannot be told which ones to keep.
        let layout = laid_out
            .then(|| {
                self.layout_command(
                    &folder.project_id,
                    &folder.project_root,
                    Kind::Remove,
                    options.commands,
                )
            })
            .flatten();
        match layout {
            Some(Err(reason)) => tracing::info!(
                root = folder.root,
                reason,
                "the layout remove command was left out"
            ),
            Some(Ok(text)) => {
                let mut checkouts: Vec<Checkout> = folder
                    .repositories
                    .iter()
                    .map(|r| Checkout {
                        worktree_path: r.worktree_path.clone(),
                        repository_path: r.repository_path.clone(),
                    })
                    .collect();
                if folder.project_is_worktree {
                    checkouts.push(project_checkout.clone());
                }
                let all_go = || -> Result<bool, TaskError> {
                    if let Some(check) = check_unused {
                        check()?;
                    }
                    Ok(checkouts.iter().all(|checkout| {
                        !exists(&checkout.worktree_path)
                            || inspect(checkout, Phase::Teardown).keep.is_none()
                    }))
                };
                if all_go()? {
                    let repositories: Vec<String> = folder
                        .repositories
                        .iter()
                        .map(|r| r.repository_path.clone())
                        .collect();
                    // The wait for a turn can be long, so the checkouts are looked at again.
                    if let Err(cause) = self.run_layout(
                        Operation::Remove,
                        Kind::Remove,
                        &text,
                        folder,
                        options.delete_branch.unwrap_or_default(),
                        None,
                        &repositories,
                        options.commands,
                        &Cancel::default(),
                        all_go,
                    ) {
                        tracing::warn!(%cause, root = folder.root, "the layout remove command failed");
                    }
                }
            }
            None => {}
        }
        // Teardown can take minutes. A thread may have joined meanwhile.
        if let Some(check) = check_unused {
            check()?;
        }
        let remove_one = |checkout: &Checkout, removal: &mut Removal| -> bool {
            if !exists(&checkout.worktree_path) {
                // Before layout, a missing checkout is one Git never made.
                if laid_out && let Err(cause) = self.git.prune_worktrees(&checkout.repository_path)
                {
                    tracing::warn!(detail = cause.detail, "could not prune worktrees");
                }
                return true;
            }
            let found = inspect(checkout, Phase::Remove);
            if let Some(reason) = found.keep {
                removal.kept.push((checkout.worktree_path.clone(), reason));
                return false;
            }
            match self.git.remove_worktree(
                &checkout.repository_path,
                &checkout.worktree_path,
                found.force,
                found.allow_untracked,
            ) {
                Ok(()) => {
                    let branch = options.delete_branch.filter(|_| {
                        !keep_branch_in.contains(&checkout.repository_path)
                            && options
                                .delete_branch_in
                                .is_none_or(|only| only.contains(&checkout.repository_path))
                    });
                    if let Some(branch) = branch
                        && let Err(cause) =
                            self.git.delete_branch(&checkout.repository_path, branch)
                    {
                        tracing::warn!(detail = cause.detail, "could not delete the branch");
                    }
                    removal.removed.push(checkout.worktree_path.clone());
                    true
                }
                Err(cause) => {
                    removal
                        .kept
                        .push((checkout.worktree_path.clone(), cause.detail));
                    false
                }
            }
        };
        let mut holders: Vec<String> = folder
            .repositories
            .iter()
            .map(|r| r.worktree_path.clone())
            .collect();
        if folder.project_is_worktree {
            holders.push(folder.project_path.clone());
        }
        let mut remaining = folder.repositories.clone();
        // After each one, so a crash leaves a record that matches the disk.
        let forget_within = |path: &str, remaining: &mut Vec<TaskFolderRepository>| {
            remaining.retain(|entry| !within(path, &entry.worktree_path));
            if options.forget {
                self.put(&TaskFolder {
                    repositories: remaining.clone(),
                    ..folder.clone()
                })
            } else {
                Ok(())
            }
        };
        // Children first: a worktree nested in another goes before the one that holds it.
        let mut ordered: Vec<&TaskFolderRepository> = folder.repositories.iter().collect();
        ordered.sort_by_key(|r| std::cmp::Reverse(depth(&r.worktree_path)));
        let holds_kept =
            |removal: &Removal, path: &str| removal.kept.iter().any(|(kept, _)| within(path, kept));
        for repository in ordered {
            let path = &repository.worktree_path;
            if holds_kept(&removal, path) {
                removal
                    .kept
                    .push((path.clone(), "holds a repository that was kept".to_owned()));
                continue;
            }
            let checkout = Checkout {
                worktree_path: path.clone(),
                repository_path: repository.repository_path.clone(),
            };
            if !remove_one(&checkout, &mut removal) {
                continue;
            }
            // A checkout held by another stays recorded until that one goes: the holder's
            // check reads the missing gitlink as its own folder, not an uncommitted change.
            if holders
                .iter()
                .any(|holder| !same(holder, path) && within(holder, path))
            {
                continue;
            }
            forget_within(path, &mut remaining)?;
        }
        let project_path = &folder.project_path;
        let project_holds_kept = holds_kept(&removal, project_path);
        if folder.project_is_worktree {
            if project_holds_kept {
                if exists(project_path) {
                    removal.kept.push((
                        project_path.clone(),
                        "holds a repository that was kept".to_owned(),
                    ));
                }
            } else if remove_one(&project_checkout, &mut removal) && !remaining.is_empty() {
                forget_within(project_path, &mut remaining)?;
            }
        } else if !project_holds_kept {
            // A folder that stays keeps its links: restoring relinks only one that is gone.
            let mut gone = remove_links(project_path, true).unwrap_or(false)
                && remove_links(project_path, false).unwrap_or(false);
            // Forced: what is left are files the thread wrote beside the links.
            if !gone && options.force && options.inspect.is_none() {
                gone = remove_tree(project_path);
            }
            if gone {
                removal.removed.push(project_path.clone());
            } else {
                removal.kept.push((
                    project_path.clone(),
                    "has files that exist only in this folder".to_owned(),
                ));
            }
        }
        if removal.kept.is_empty() {
            let mut gone = remove_links(&folder.root, false).unwrap_or(false);
            if !gone && options.force && options.inspect.is_none() {
                gone = remove_tree(&folder.root);
            }
            if !gone {
                removal.kept.push((
                    folder.root.clone(),
                    "has files that exist only in this folder".to_owned(),
                ));
            } else if options.forget {
                self.host.remove_task_folder(&folder.root).map_err(failed(
                    Operation::Remove,
                    "Could not forget the task folder",
                ))?;
                lock(&self.failed).remove(&folder.root);
            }
        }
        Ok(removal)
    }

    /// Threads using the worktree at `path`, archived ones included: at it or inside it, as
    /// written or once links are resolved.
    pub fn worktree_thread_ids(&self, path: &str) -> Result<Vec<ThreadId>, TaskError> {
        let bindings = self.host.thread_worktrees().map_err(failed(
            Operation::Read,
            "Could not list the threads' worktrees",
        ))?;
        let real_path = real(path);
        Ok(bindings
            .into_iter()
            .filter(|(_, stored)| within(path, stored) || within(&real_path, &real(stored)))
            .map(|(thread, _)| thread)
            .collect())
    }

    /// What [`remove_worktree`](Self::remove_worktree) would take away at `path`.
    pub fn contents(&self, path: &str) -> Result<Contents, TaskError> {
        let target = resolve(path);
        let found = self.find(&target)?;
        let Some(folder) = found.filter(|f| target == f.root || target == f.project_path) else {
            return Ok(Contents {
                checkouts: vec![(paths::basename(&target).to_owned(), target)],
                own_files: Ok(false),
            });
        };
        let mut checkouts: Vec<(String, String)> = Vec::new();
        if folder.project_is_worktree {
            let name = paths::basename(&folder.project_root).to_owned();
            checkouts.push((name, folder.project_path.clone()));
        }
        checkouts.extend(
            folder
                .repositories
                .into_iter()
                .map(|repository| (repository.name, repository.worktree_path)),
        );
        let own_files = match exists(&folder.root) {
            true => holds_files(&folder.root, &checkouts).map_err(|cause| cause.to_string()),
            false => Ok(false),
        };
        Ok(Contents {
            checkouts,
            own_files,
        })
    }

    /// Removes the worktree at `path` for good, or the whole task folder when `path` is its
    /// root or project folder, unless a project or a thread still uses it.
    pub fn remove_worktree(
        &self,
        cwd: &str,
        path: &str,
        force: bool,
        commands: Permission<'_>,
    ) -> Result<(), TaskError> {
        let target = paths::resolve(cwd, path);
        let initial = self.find(&target)?;
        let _lease = self
            .leases
            .workspace(initial.as_ref().map_or(&target, |f| &f.project_path));
        // Read again under the lease: an add or remove may have changed the folder.
        let found = match initial {
            Some(_) => {
                let found = self.find(&target)?;
                if found.is_none() && !exists(&target) {
                    return Ok(());
                }
                found
            }
            None => None,
        };
        let folder = found
            .as_ref()
            .filter(|f| target == f.root || target == f.project_path);
        let mut removed_paths = Vec::new();
        match folder {
            None => removed_paths.push(target.clone()),
            Some(folder) => {
                removed_paths.push(folder.root.clone());
                removed_paths.extend(folder.repositories.iter().map(|r| r.worktree_path.clone()));
            }
        }
        // A project added through a link into the worktree only matches once resolved.
        removed_paths.extend(removed_paths.clone().iter().map(|p| real(p)));
        let projects = self.host.projects().map_err(failed(
            Operation::Remove,
            "Could not check which projects use the worktree",
        ))?;
        for project in projects {
            let root = resolve(&project.workspace_root);
            let real_root = real(&root);
            if removed_paths
                .iter()
                .any(|removed| within(removed, &root) || within(removed, &real_root))
            {
                return Err(error(
                    Operation::Remove,
                    format!(
                        "The worktree is still used by the project \"{}\".",
                        project.title
                    ),
                ));
            }
        }
        // A client can attach a thread at any point up to the removal.
        let users = found.as_ref().map_or(&target, |f| &f.root).clone();
        let check_unused = || {
            if self.worktree_thread_ids(&users)?.is_empty() {
                Ok(())
            } else {
                Err(error(
                    Operation::Remove,
                    "The worktree is still used by a thread.",
                ))
            }
        };
        let Some(folder) = folder else {
            check_unused()?;
            return self
                .git
                .remove_worktree(cwd, path, force, false)
                .map_err(failed(Operation::Remove, "Could not remove the worktree"));
        };
        let removal = self.remove_locked(
            folder,
            &Remove {
                force,
                forget: true,
                commands,
                delete_branch: None,
                delete_branch_in: None,
                inspect: None,
            },
            Some(&check_unused),
        )?;
        if removal.kept.is_empty() {
            return Ok(());
        }
        let kept: Vec<String> = removal
            .kept
            .iter()
            .map(|(path, reason)| format!("{path} ({reason})"))
            .collect();
        Err(error(
            Operation::Remove,
            format!("Kept {}.", kept.join(", ")),
        ))
    }

    /// Gives a tracked repository its worktree in a thread's task folder, on the thread's
    /// branch.
    pub fn add_repository(
        &self,
        thread_id: &ThreadId,
        repository_path: &str,
        start_from_origin: Option<bool>,
    ) -> Result<TaskFolder, TaskError> {
        let operation = Operation::AddRepository;
        let refuse = |detail: String| error(operation, detail);
        let thread = || -> Result<(ProjectId, String, String), TaskError> {
            let thread = self
                .host
                .thread(thread_id)
                .map_err(failed(operation, "Could not read the thread"))?;
            match thread {
                Some(Thread {
                    project_id,
                    worktree_path: Some(path),
                    branch: Some(branch),
                }) => Ok((project_id, path, branch)),
                _ => Err(refuse(
                    "This thread does not work in a worktree.".to_owned(),
                )),
            }
        };
        let (project_id, worktree_path, _) = thread()?;
        let from_origin = match start_from_origin {
            Some(value) => value,
            None => self
                .host
                .start_from_origin(&project_id)
                .map_err(failed(operation, "Could not read settings"))?,
        };
        let found = self.require(operation, &worktree_path)?;
        let _lease = self.leases.workspace(&found.project_path);
        // Read again under the lease: the thread or the folder may have changed.
        let (_, worktree_path, thread_branch) = thread()?;
        let folder = self.require(operation, &found.root)?;
        if self.find(&worktree_path)?.map(|f| f.root) != Some(folder.root.clone()) {
            return Err(refuse(
                "This thread does not work in a worktree.".to_owned(),
            ));
        }
        // The thread's record lags a rename, so a checkout says which branch it is.
        let checked_out = if folder.project_is_worktree {
            Some(folder.project_path.clone())
        } else {
            folder.repositories.first().map(|r| r.worktree_path.clone())
        };
        let branch = checked_out
            .and_then(|path| self.git.current_branch(&path))
            .unwrap_or(thread_branch);
        let project = self.project(operation, &folder.project_id)?;
        let repository = resolve(repository_path);
        let Some(tracked) = self
            .tracked_folders(&project)
            .into_iter()
            .find(|f| same(&resolve(&f.path), &repository))
        else {
            return Err(refuse(format!(
                "\"{repository_path}\" is not a tracked folder of the project."
            )));
        };
        let name = tracked.name;
        if !is_repository(&repository) {
            return Err(refuse(format!(
                "\"{repository_path}\" is not a Git repository."
            )));
        }
        if is_submodule(&repository) {
            return Err(refuse(format!(
                "{name} is a submodule, so it comes with its repository."
            )));
        }
        if folder
            .repositories
            .iter()
            .any(|r| same(&r.repository_path, &repository))
        {
            return Err(refuse(format!(
                "{name} already has a worktree in this thread."
            )));
        }
        if !within(&folder.anchor, &repository) {
            return Err(refuse(format!(
                "{name} lies outside the folders this thread's worktree was laid out for. Start a new worktree thread to include it."
            )));
        }
        let path = mapped(&folder, &repository);
        let inside_linked = !folder.project_is_worktree
            && within(&folder.project_root, &repository)
            && !same(&repository, &folder.project_root);
        // The link can be the path itself or a folder above it.
        let was_linked = inside_linked
            && paths::real_path(&path)
                .ok()
                .zip(paths::real_path(&repository).ok())
                .is_some_and(|(a, b)| a == b);
        let opened = if inside_linked {
            let relative =
                paths::relative_within(&folder.project_root, &repository).unwrap_or_default();
            open_linked_path(&folder.project_root, &folder.project_path, &relative)
                .map_err(failed(operation, "Could not prepare the folder"))?
        } else {
            true
        };
        if !opened || occupied(&path) {
            return Err(refuse(format!(
                "{path} already holds files, so no worktree can go there."
            )));
        }
        let existing = self
            .git
            .local_branches(&repository)
            .map_err(failed(operation, "Could not list branches"))?
            .contains(&branch);
        // The link the worktree replaced comes back when the worktree does not stay.
        let undo = |remove: bool| {
            if remove && occupied(&path) {
                let removed = self.git.remove_worktree(&repository, &path, true, false);
                if removed.is_ok() && !existing {
                    let _ = self.git.delete_branch(&repository, &branch);
                }
            }
            if was_linked {
                // Git may or may not have left an empty folder where the link was.
                let _ = fs::remove_dir(&path);
                if let Err(cause) = symlink(&repository, &path) {
                    tracing::warn!(%cause, path, "could not link the repository back");
                }
            }
        };
        let made = (|| -> Result<(), Failure> {
            fs::create_dir_all(paths::parent(&path))?;
            let cancel = Cancel::default();
            if existing {
                let request = NewWorktree {
                    repository: &repository,
                    ref_name: &branch,
                    new_ref_name: None,
                    base_ref_name: None,
                    path: &path,
                };
                self.git.create_worktree(&request, &cancel, &mut |_| {})
            } else {
                let (ref_name, base_ref) =
                    self.repository_start(&repository, from_origin, folder.base_branch.as_deref())?;
                let request = NewWorktree {
                    repository: &repository,
                    ref_name: &ref_name,
                    new_ref_name: Some(&branch),
                    base_ref_name: Some(&base_ref),
                    path: &path,
                };
                self.git.create_worktree(&request, &cancel, &mut |_| {})
            }
        })();
        if let Err(cause) = made {
            undo(true);
            return Err(refuse(format!(
                "Could not create the {name} worktree: {}",
                cause.detail
            )));
        }
        let mut updated = folder.clone();
        updated.repositories.push(TaskFolderRepository {
            repository_path: repository.clone(),
            worktree_path: path.clone(),
            name,
        });
        if let Err(cause) = self.put(&updated) {
            undo(true);
            return Err(cause);
        }
        Ok(updated)
    }

    /// Renames the branch in every checkout to one name free in all of them.
    pub fn rename_branch(
        &self,
        root: &str,
        old_branch: &str,
        new_branch: &str,
    ) -> Result<String, TaskError> {
        let found = self.require(Operation::Create, root)?;
        let _lease = self.leases.workspace(&found.project_path);
        let folder = self.require(Operation::Create, &found.root)?;
        let mut checkouts: Vec<(&str, &str)> = Vec::new();
        if folder.project_is_worktree {
            checkouts.push((&folder.project_root, &folder.project_path));
        }
        checkouts.extend(
            folder
                .repositories
                .iter()
                .map(|r| (r.repository_path.as_str(), r.worktree_path.as_str())),
        );
        if checkouts.is_empty() || old_branch == new_branch {
            return Ok(old_branch.to_owned());
        }
        let cwds: Vec<String> = checkouts
            .iter()
            .map(|(_, path)| (*path).to_owned())
            .collect();
        let mut keys: Vec<String> = checkouts
            .iter()
            .map(|(repository, _)| {
                let key = real(&common_git_dir(repository));
                if cfg!(windows) {
                    key.to_lowercase()
                } else {
                    key
                }
            })
            .collect();
        keys.sort();
        keys.dedup();
        let _turns: Vec<_> = keys.iter().map(|key| self.renames.wait(key)).collect();
        let mut names = self.branch_names(&cwds)?;
        for list in &mut names {
            list.retain(|existing| existing != old_branch);
        }
        let branch = free_branch_name(new_branch, &names);
        for (at, cwd) in cwds.iter().enumerate() {
            if let Err(cause) = self.git.rename_branch(cwd, old_branch, &branch) {
                // One name everywhere or the old one everywhere.
                for renamed in &cwds[..at] {
                    if let Err(undo) = self.git.rename_branch(renamed, &branch, old_branch) {
                        tracing::warn!(
                            detail = undo.detail,
                            renamed,
                            "could not restore the branch name"
                        );
                    }
                }
                return Err(error(
                    Operation::Create,
                    format!("Could not rename the branch: {}", cause.detail),
                ));
            }
        }
        Ok(branch)
    }

    /// Puts back whatever is missing; `recreate` checks a branch out again at a path. The
    /// caller holds the workspace lease.
    pub fn restore(
        &self,
        folder: &TaskFolder,
        branch: &str,
        commands: Permission<'_>,
        recreate: &dyn Fn(&Checkout) -> Result<(), Failure>,
    ) -> Result<(), TaskError> {
        let cannot = |cause: Failure| {
            error(
                Operation::Create,
                format!("Could not restore the worktrees: {}", cause.detail),
            )
        };
        // A package manager may replace an ignored dependency's worktree with its own clone;
        // the thread resumes without it, unless the project tracks it by hand.
        let ignored: Vec<String> = project::load(&folder.project_root)
            .and_then(|file| file.ignore_repositories)
            .unwrap_or_default()
            .iter()
            .map(|entry| paths::resolve(&folder.project_root, entry))
            .collect();
        let cloned: Vec<String> = folder
            .repositories
            .iter()
            .filter(|r| {
                ignored.iter().any(|root| within(root, &r.repository_path))
                    && within(&folder.project_root, &r.repository_path)
                    && within(&folder.project_path, &r.worktree_path)
                    && fs::symlink_metadata(paths::join(&r.worktree_path, ".git"))
                        .is_ok_and(|info| info.is_dir())
            })
            .map(|r| r.repository_path.clone())
            .collect();
        let mut repositories = folder.repositories.clone();
        if !cloned.is_empty() {
            let project = self.project(Operation::Create, &folder.project_id)?;
            let by_hand: Vec<String> = project
                .tracked_folders
                .iter()
                .filter(|f| f.discovered != Some(true))
                .map(|f| resolve(&f.path))
                .collect();
            let before = repositories.len();
            repositories.retain(|r| {
                !cloned.contains(&r.repository_path)
                    || by_hand
                        .iter()
                        .any(|f| same(f, &resolve(&r.repository_path)))
            });
            if repositories.len() != before {
                self.put(&TaskFolder {
                    repositories: repositories.clone(),
                    ..folder.clone()
                })?;
            }
        }
        let missing =
            !exists(&folder.project_path) || repositories.iter().any(|r| !exists(&r.worktree_path));
        let layout = missing
            .then(|| {
                self.layout_command(
                    &folder.project_id,
                    &folder.project_root,
                    Kind::Create,
                    commands,
                )
            })
            .flatten();
        match layout {
            Some(Err(reason)) => tracing::info!(
                root = folder.root,
                reason,
                "restoring plain checkouts instead of the project's layout"
            ),
            Some(Ok(text)) => {
                fs::create_dir_all(&folder.root).map_err(|e| cannot(e.into()))?;
                let paths: Vec<String> = repositories
                    .iter()
                    .map(|r| r.repository_path.clone())
                    .collect();
                if let Err(cause) = self.run_layout(
                    Operation::Create,
                    Kind::Create,
                    &text,
                    folder,
                    branch,
                    None,
                    &paths,
                    commands,
                    &Cancel::default(),
                    || Ok(true),
                ) {
                    tracing::warn!(%cause, "the layout command failed while restoring");
                }
            }
            None => {}
        }
        let recreate_missing = |checkout: Checkout| -> Result<(), TaskError> {
            if is_repository(&checkout.worktree_path) {
                // Another checkout in its place is not the thread's.
                if linked_git_dir(&checkout).is_some() {
                    return Ok(());
                }
                let shown = paths::relative_within(&folder.project_path, &checkout.worktree_path)
                    .unwrap_or_else(|| checkout.worktree_path.clone());
                let shown = if shown.is_empty() {
                    "The thread's folder".to_owned()
                } else {
                    format!("The {shown} folder")
                };
                return Err(error(
                    Operation::Create,
                    format!(
                        "{shown} holds a separate checkout instead of the thread's worktree. Move it away and try again."
                    ),
                ));
            }
            // A parent that cannot be made fails `recreate`, which names the checkout.
            let _ = fs::create_dir_all(paths::parent(&checkout.worktree_path));
            recreate(&checkout).map_err(cannot)
        };
        if folder.project_is_worktree {
            recreate_missing(Checkout {
                worktree_path: folder.project_path.clone(),
                repository_path: folder.project_root.clone(),
            })?;
        } else if !exists(&folder.project_path) {
            let project = self.project(Operation::Create, &folder.project_id)?;
            let mut tracked: Vec<String> = self
                .tracked_folders(&project)
                .iter()
                .map(|f| resolve(&f.path))
                .filter(|path| is_repository(path))
                .collect();
            // A recorded repository the project no longer tracks still gets its worktree.
            tracked.extend(repositories.iter().map(|r| r.repository_path.clone()));
            link_folder(&folder.project_root, &folder.project_path, &tracked)
                .map_err(|e| cannot(e.into()))?;
        }
        repositories.sort_by_key(|r| depth(&r.worktree_path));
        for repository in repositories {
            recreate_missing(Checkout {
                worktree_path: repository.worktree_path,
                repository_path: repository.repository_path,
            })?;
        }
        Ok(())
    }
}

fn refused(why: &str) -> String {
    format!(
        "This project lays out its worktrees with its own command (worktreeLayout in {}), {why}",
        project::FILE_NAME
    )
}

fn remove_tree(path: &str) -> bool {
    match fs::remove_dir_all(path) {
        Ok(()) => true,
        Err(cause) => cause.kind() == io::ErrorKind::NotFound,
    }
}

/// What one `create` call has made so far, for its rollback.
struct Attempt<'a> {
    input: &'a Create<'a>,
    branch: String,
    missing_in: HashSet<String>,
    checked_out_from: Vec<String>,
    created: Mutex<Vec<TaskFolderRepository>>,
    /// Where this attempt made the branch.
    made_in: Mutex<HashSet<String>>,
    had_branch: HashSet<String>,
    layout_started: bool,
    not_copied: Mutex<Vec<String>>,
}

impl Attempt<'_> {
    fn files(&self, name: &str, claimed: Claimed) {
        match claimed {
            Claimed::Files(done, total) => {
                let what = format!("ignored files of {name}");
                (self.input.on_repository)(&what, done, total);
            }
            Claimed::NotCopied(detail) => {
                lock(&self.not_copied).push(format!("{name}: {detail}"));
            }
            Claimed::Branch | Claimed::Worktree => {}
        }
    }

    fn record(&self, cwd: &str, failure: Option<&Failure>) {
        if self.missing_in.contains(cwd) && !failure.is_some_and(|f| f.branch_refused) {
            lock(&self.made_in).insert(cwd.to_owned());
        }
    }

    fn folder(&self, empty: &TaskFolder) -> TaskFolder {
        TaskFolder {
            repositories: lock(&self.created).clone(),
            ..empty.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_names_stay_free_in_every_repository() {
        let names = |list: &[&[&str]]| -> Vec<Vec<String>> {
            list.iter()
                .map(|l| l.iter().map(|s| (*s).to_owned()).collect())
                .collect()
        };
        assert_eq!(
            free_branch_name("feature", &names(&[&["main"], &[]])),
            "feature"
        );
        assert_eq!(
            free_branch_name("feature", &names(&[&[], &["Feature"]])),
            "feature-2"
        );
        assert_eq!(
            free_branch_name("feature", &names(&[&["feature/a"]])),
            "feature-2"
        );
        assert_eq!(
            free_branch_name("Feat/add-search", &names(&[&["feat"]])),
            "Feat-add-search"
        );
        assert!(is_temporary_branch("vanish/0a1b2c3d"));
        assert!(!is_temporary_branch("vanish/feature"));
        assert_eq!(
            flatten_temporary_branch("vanish/0a1b2c3d"),
            "vanish-0a1b2c3d"
        );
    }
}
