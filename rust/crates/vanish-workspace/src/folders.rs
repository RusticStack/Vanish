//! The repositories inside a project folder, read from disk each time.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::git::{self, Git};
use crate::paths;
use crate::types::TrackedFolder;

const TRACKED_MAX: usize = 128;
const THREAD_SUBMODULES_MAX: usize = 32;
const FOLDER_NAME_MAX: usize = 128;
const GITFILE_MAX_BYTES: u64 = 1024 * 1024;
const CODE_WORKSPACE: &str = ".code-workspace";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FolderSource {
    CodeWorkspace,
    Child,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedFolder {
    pub path: String,
    pub name: String,
    pub is_git_repository: bool,
    pub source: FolderSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scan {
    pub workspace_root: String,
    pub is_git_repository: bool,
    pub code_workspace_file: Option<String>,
    pub folders: Vec<ScannedFolder>,
}

#[derive(Debug, thiserror::Error)]
#[error("Could not read {0}.")]
pub struct ScanError(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderState {
    Git,
    Plain,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFolder {
    #[serde(flatten)]
    pub folder: TrackedFolder,
    pub state: FolderState,
    /// Only ever `false`, for a repository with nothing committed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_commits: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadFolder {
    pub name: String,
    pub path: String,
    pub is_git_repository: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_path: Option<String>,
}

/// Skips anything but a regular file, so a pipe cannot hang a scan.
fn read_text(path: &str) -> Option<String> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(4 * GITFILE_MAX_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

fn real_or(path: &str) -> String {
    paths::real_path(path).unwrap_or_else(|_| path.to_owned())
}

/// Past a `[section]` header at the start of `line`: its inner text and what follows.
fn section(line: &str) -> Option<(&str, &str)> {
    let inner = line.trim_start().strip_prefix('[')?;
    let mut quoted = false;
    let mut escaped = false;
    for (at, c) in inner.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ']' if !quoted => return Some((&inner[..at], &inner[at + 1..])),
            _ => {}
        }
    }
    None
}

/// The name of a `[submodule.x]` or `[submodule "x"]` header.
fn submodule_name(header: &str) -> Option<String> {
    let rest = header
        .get(..9)
        .filter(|p| p.eq_ignore_ascii_case("submodule"))
        .map(|_| &header[9..])?;
    let (dotted, rest) = match rest.strip_prefix('.') {
        Some(rest) => {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
                .unwrap_or(rest.len());
            (Some(rest[..end].to_ascii_lowercase()), &rest[end..])
        }
        None => (None, rest),
    };
    let quoted = if rest.is_empty() {
        None
    } else {
        let trimmed = rest.trim_start();
        if trimmed.len() == rest.len() {
            return None;
        }
        let body = trimmed.strip_prefix('"')?.strip_suffix('"')?;
        let mut name = String::new();
        let mut chars = body.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => name.push(chars.next()?),
                '"' => return None,
                other => name.push(other),
            }
        }
        Some(name)
    };
    match (dotted, quoted) {
        (Some(dotted), Some(quoted)) => Some(format!("{dotted}.{quoted}")),
        (dotted, quoted) => dotted.or(quoted),
    }
}

/// The submodule paths of a `.gitmodules`, read as Git reads a config file.
#[must_use]
pub fn gitmodules_paths(text: &str) -> Vec<String> {
    let mut lines = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line));
    let mut order: Vec<String> = Vec::new();
    let mut found: HashMap<String, String> = HashMap::new();
    let mut submodule: Option<String> = None;
    while let Some(line) = lines.next() {
        let mut rest = line;
        while let Some((header, after)) = section(rest) {
            submodule = submodule_name(header);
            rest = after;
        }
        let Some((key, raw)) = rest.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !key.starts_with(|c: char| c.is_ascii_alphabetic())
            || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            continue;
        }
        let mut raw: Vec<char> = raw.chars().collect();
        let mut value = String::new();
        let mut blank = String::new();
        let mut quoted = false;
        let mut at = 0;
        while at < raw.len() {
            let c = raw[at];
            at += 1;
            if !quoted && matches!(c, ' ' | '\t' | '\r') {
                if !value.is_empty() {
                    blank.push(c);
                }
                continue;
            }
            if !quoted && (c == '#' || c == ';') {
                break;
            }
            value.push_str(&blank);
            blank.clear();
            if c == '"' {
                quoted = !quoted;
            } else if c != '\\' {
                value.push(c);
            } else if at == raw.len() {
                raw.extend(lines.next().unwrap_or_default().chars());
            } else {
                value.push(match raw[at] {
                    'n' => '\n',
                    't' => '\t',
                    'b' => '\u{8}',
                    other => other,
                });
                at += 1;
            }
        }
        if let Some(name) = &submodule
            && key.eq_ignore_ascii_case("path")
        {
            if !found.contains_key(name) {
                order.push(name.clone());
            }
            found.insert(name.clone(), value.trim_end_matches('/').to_owned());
        }
    }
    order
        .iter()
        .filter_map(|name| found.remove(name))
        .filter(|path| !path.is_empty())
        .collect()
}

/// Whole graphemes up to 128 UTF-16 units.
fn bounded_name(name: &str) -> String {
    let mut out = String::new();
    let mut units = 0;
    for grapheme in name.trim().graphemes(true) {
        units += grapheme.encode_utf16().count();
        if units > FOLDER_NAME_MAX {
            break;
        }
        out.push_str(grapheme);
    }
    out.trim_end().to_owned()
}

/// What one scan has already read.
#[derive(Default)]
struct Probe {
    declared: HashMap<String, Vec<String>>,
}

impl Probe {
    fn declared(&mut self, gitmodules: String) -> &[String] {
        self.declared.entry(gitmodules).or_insert_with_key(|path| {
            read_text(path).map_or_else(Vec::new, |text| gitmodules_paths(&text))
        })
    }

    fn is_declared_submodule(&mut self, folder: &str) -> bool {
        let mut parent = paths::parent(folder);
        loop {
            if exists(&paths::join(&parent, ".git")) {
                let relative = paths::relative_within(&parent, folder).unwrap_or_default();
                return self
                    .declared(paths::join(&parent, ".gitmodules"))
                    .contains(&relative);
            }
            if paths::is_root(&parent) {
                return false;
            }
            parent = paths::parent(&parent);
        }
    }

    /// Whether a folder's history is its own, not a worktree's or a submodule's.
    fn owns_history(&mut self, folder: &str) -> bool {
        let entry = paths::join(folder, ".git");
        let Ok(info) = fs::metadata(&entry) else {
            return false;
        };
        if info.is_dir() {
            return true;
        }
        if !info.is_file() || info.len() > GITFILE_MAX_BYTES {
            return false;
        }
        let Some(target) = read_text(&entry).and_then(|text| {
            let target = text
                .strip_prefix("gitdir: ")?
                .trim_end_matches(['\r', '\n']);
            (!target.is_empty()).then(|| target.to_owned())
        }) else {
            return false;
        };
        let checkout = real_or(folder);
        let git_dir = paths::resolve(&checkout, &target);
        let inside = |name: &str| paths::join(&git_dir, name);
        !exists(&inside("commondir"))
            && Path::new(&inside("HEAD")).is_file()
            && Path::new(&inside("objects")).is_dir()
            && Path::new(&inside("refs")).is_dir()
            && !self.is_declared_submodule(&checkout)
    }
}

struct Child {
    name: String,
    is_link: bool,
}

/// The entries of a folder that may be folders, in UTF-16 order.
fn child_folders(folder: &str) -> std::io::Result<Vec<Child>> {
    let mut children: Vec<Child> = fs::read_dir(folder)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let kind = entry.file_type().ok()?;
            let name = entry.file_name().into_string().ok()?;
            ((kind.is_dir() || kind.is_symlink()) && name != ".git" && name != "node_modules")
                .then_some(Child {
                    name,
                    is_link: kind.is_symlink(),
                })
        })
        .collect();
    children.sort_by(|a, b| a.name.encode_utf16().cmp(b.name.encode_utf16()));
    Ok(children)
}

#[derive(Deserialize)]
struct CodeWorkspace {
    folders: Vec<CodeWorkspaceEntry>,
}

#[derive(Deserialize)]
struct CodeWorkspaceEntry {
    path: Option<String>,
    name: Option<String>,
}

fn code_workspace(root: &str, file: &str) -> Option<Vec<(String, String)>> {
    let text = read_text(&paths::join(root, file))?;
    let document: serde_json::Value =
        serde_json::from_str(&crate::project::strip_lenient_json(&text)).ok()?;
    if !document.is_object() {
        return None;
    }
    let document: CodeWorkspace = serde_json::from_value(document).ok()?;
    Some(
        document
            .folders
            .into_iter()
            .filter_map(|entry| {
                let path = entry.path.filter(|path| !path.is_empty())?;
                let resolved = paths::resolve(root, &path);
                if resolved != resolved.trim() {
                    return None;
                }
                let mut name = bounded_name(entry.name.as_deref().unwrap_or_default());
                if name.is_empty() {
                    name = bounded_name(paths::basename(&resolved));
                }
                Some((resolved, name))
            })
            .collect(),
    )
}

/// `ignored` is set when discovering, which keeps only what is inside the root.
fn scan_with(probe: &mut Probe, root: &str, ignored: Option<&[String]>) -> Result<Scan, ScanError> {
    let unreadable = || ScanError(root.to_owned());
    let names: Vec<String> = fs::read_dir(root)
        .map_err(|_| unreadable())?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    let mut workspace_files: Vec<&String> = names
        .iter()
        .filter(|name| name.ends_with(CODE_WORKSPACE))
        .collect();
    workspace_files.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let (mut file, mut listed) = (None, Vec::new());
    for name in workspace_files {
        if let Some(folders) = code_workspace(root, name) {
            file = Some(paths::join(root, name));
            listed = folders;
            break;
        }
    }
    let discovering = ignored.is_some();
    // Opening a network folder signs in to its host, and discovery drops it anyway.
    listed.retain(|(path, _)| {
        !discovering || !paths::is_network_path(path) || paths::is_within(root, path)
    });

    let mix = names.iter().any(|name| name == "mix.exs");
    let mut eligible = child_folders(root).map_err(|_| unreadable())?;
    eligible.retain(|child| !mix || child.name != "deps");

    // Ignored folders are left unread unless a link leads into one.
    let ignored = ignored.unwrap_or_default();
    let real_ignored: Vec<String> = ignored.iter().map(|path| real_or(path)).collect();
    let is_ignored = |folder: &str| ignored.iter().any(|entry| paths::is_within(entry, folder));
    let overlaps = |link: &str| {
        Path::new(link).is_dir() && {
            let real = real_or(link);
            is_ignored(link)
                || real_ignored.iter().any(|entry| {
                    paths::is_within_real(entry, &real) || paths::is_within_real(&real, entry)
                })
        }
    };
    enum Staged {
        Own(String, String),
        Wrapper(String, Vec<String>),
    }
    let mut staged = Vec::new();
    let mut links = Vec::new();
    for child in &eligible {
        let folder = paths::join(root, &child.name);
        if child.is_link {
            links.push(folder.clone());
        }
        let has_git = exists(&paths::join(&folder, ".git"));
        if has_git && probe.owns_history(&folder) {
            staged.push(Staged::Own(folder, bounded_name(&child.name)));
        } else if !has_git && !child.name.starts_with('.') {
            let nested: Vec<String> = child_folders(&folder)
                .unwrap_or_default()
                .into_iter()
                .filter(|nested| !nested.name.starts_with('.'))
                .map(|nested| {
                    let path = paths::join(&folder, &nested.name);
                    if nested.is_link {
                        links.push(path.clone());
                    }
                    path
                })
                .collect();
            staged.push(Staged::Wrapper(folder, nested));
        }
    }
    let prune = !ignored.is_empty() && !links.iter().any(|link| overlaps(link));
    let mut children = Vec::new();
    for stage in staged {
        match stage {
            Staged::Own(path, name) => children.push((path, name)),
            Staged::Wrapper(wrapper, nested) => {
                if prune && is_ignored(&wrapper) {
                    continue;
                }
                for path in nested {
                    if !(prune && is_ignored(&path)) && probe.owns_history(&path) {
                        let name = bounded_name(paths::basename(&path));
                        children.push((path, name));
                    }
                }
            }
        }
    }

    let submodules: HashSet<String> = probe
        .declared(paths::join(root, ".gitmodules"))
        .iter()
        .cloned()
        .collect();
    let real_root = real_or(root);
    let mut seen = HashSet::new();
    let folders = listed
        .into_iter()
        .map(|folder| (folder, FolderSource::CodeWorkspace))
        .chain(
            children
                .into_iter()
                .map(|folder| (folder, FolderSource::Child)),
        )
        .filter_map(|((path, name), source)| {
            let real = real_or(&path);
            // The root itself, or a folder that holds it.
            if paths::is_within_real(&real, &real_root) || !seen.insert(real) {
                return None;
            }
            let submodule = paths::relative_within(root, &path)
                .is_some_and(|relative| submodules.contains(&relative));
            let is_git_repository = exists(&paths::join(&path, ".git"));
            (!submodule && (is_git_repository || exists(&path))).then_some(ScannedFolder {
                path,
                name,
                is_git_repository,
                source,
            })
        })
        .collect();
    Ok(Scan {
        workspace_root: root.to_owned(),
        is_git_repository: exists(&paths::join(root, ".git")),
        code_workspace_file: file,
        folders,
    })
}

fn resolved_root(workspace_root: &str, home: &str) -> String {
    let expanded = paths::expand_home(workspace_root.trim(), home);
    paths::absolute(&expanded).unwrap_or(expanded)
}

/// The folders a new project could track.
pub fn scan(workspace_root: &str, home: &str) -> Result<Scan, ScanError> {
    let mut scan = scan_with(
        &mut Probe::default(),
        &resolved_root(workspace_root, home),
        None,
    )?;
    scan.folders.truncate(TRACKED_MAX);
    Ok(scan)
}

/// The repositories inside a project folder.
#[must_use]
pub fn discover(workspace_root: &str, home: &str) -> Vec<TrackedFolder> {
    let root = resolved_root(workspace_root, home);
    let ignored: Vec<String> = read_text(&paths::join(&root, crate::project::FILE_NAME))
        .and_then(|text| crate::project::parse(&text))
        .and_then(|file| file.ignore_repositories)
        .unwrap_or_default()
        .iter()
        .map(|entry| paths::resolve(&root, entry))
        .collect();
    if ignored.iter().any(|entry| paths::is_within(entry, &root)) {
        return Vec::new();
    }
    let mut probe = Probe::default();
    let Ok(scan) = scan_with(&mut probe, &root, Some(&ignored)) else {
        return Vec::new();
    };
    let real_root = real_or(&root);
    scan.folders
        .into_iter()
        .filter(|folder| {
            folder.is_git_repository
                && !ignored
                    .iter()
                    .any(|entry| paths::is_within(entry, &folder.path))
        })
        .filter(|folder| {
            let real = real_or(&folder.path);
            real != real_root
                && paths::is_within_real(&real_root, &real)
                && probe.owns_history(&folder.path)
        })
        .map(|folder| TrackedFolder {
            path: folder.path,
            name: folder.name,
            discovered: true,
        })
        .collect()
}

/// What was found, then what someone added by hand, 128 at most.
#[must_use]
pub fn merge(mut discovered: Vec<TrackedFolder>, tracked: &[TrackedFolder]) -> Vec<TrackedFolder> {
    let found: HashSet<&str> = discovered
        .iter()
        .map(|folder| folder.path.as_str())
        .collect();
    let added: Vec<TrackedFolder> = tracked
        .iter()
        .filter(|folder| !folder.discovered && !found.contains(folder.path.as_str()))
        .take(TRACKED_MAX)
        .cloned()
        .collect();
    discovered.truncate(TRACKED_MAX - added.len());
    discovered.extend(added);
    discovered
}

/// Each folder with whether it is still there and holds a repository.
#[must_use]
pub fn classify(git: &dyn Git, folders: Vec<TrackedFolder>) -> Vec<WorkspaceFolder> {
    folders
        .into_iter()
        .map(|folder| {
            let state = if exists(&paths::join(&folder.path, ".git")) {
                FolderState::Git
            } else if exists(&folder.path) {
                FolderState::Plain
            } else {
                FolderState::Missing
            };
            let empty = state == FolderState::Git
                && git::collect(
                    git,
                    &folder.path,
                    &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
                    &[],
                    std::time::Duration::from_secs(10),
                    1024,
                )
                .is_some_and(|output| output.code == 1);
            WorkspaceFolder {
                folder,
                state,
                has_commits: empty.then_some(false),
            }
        })
        .collect()
}

/// The initialized submodules below a thread's repositories, 32 at most. Each root is
/// a checkout and the repository folder it stands for.
#[must_use]
pub fn thread_submodules(roots: &[(String, String)]) -> Vec<ThreadFolder> {
    fn below(
        path: &str,
        identity: &str,
        visited: &mut HashSet<String>,
        found: &mut Vec<ThreadFolder>,
    ) {
        let text = read_text(&paths::join(path, ".gitmodules")).unwrap_or_default();
        let mut declared = gitmodules_paths(&text);
        let mut unique = HashSet::new();
        declared.retain(|relative| unique.insert(relative.clone()));
        for relative in declared {
            let folder = paths::resolve(path, &relative);
            if folder == path
                || !paths::is_within(path, &folder)
                || !exists(&paths::join(&folder, ".git"))
            {
                continue;
            }
            let real = real_or(&folder);
            if !paths::is_within_real(&real_or(path), &real)
                || found.len() >= THREAD_SUBMODULES_MAX
                || !visited.insert(real)
            {
                continue;
            }
            let repository = paths::resolve(identity, &relative);
            found.push(ThreadFolder {
                name: paths::basename(&folder).to_owned(),
                path: folder.clone(),
                is_git_repository: true,
                repository_path: (repository != folder).then(|| repository.clone()),
            });
            below(&folder, &repository, visited, found);
        }
    }
    let mut visited: HashSet<String> = roots.iter().map(|(path, _)| real_or(path)).collect();
    let mut found = Vec::new();
    for (path, identity) in roots {
        below(path, identity, &mut visited, &mut found);
    }
    found.retain(|folder| !roots.iter().any(|(path, _)| *path == folder.path));
    found
}
