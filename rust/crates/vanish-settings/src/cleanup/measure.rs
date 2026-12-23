//! Walking a folder before it may be deleted: its reclaimable size, and whether it hides a Git
//! repository that would go with it.

use std::collections::HashSet;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::Instant;

use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use vanish_git::{Git, GitCommand};

use super::inspect::Checks;
use crate::{files, paths};

const ENTRY_LIMIT: usize = 2_000_000;
pub const INCOMPLETE: &str = "worktree could not be fully inspected";
pub const NESTED: &str = "contains a nested Git repository";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Walk {
    /// Only the size; stops at the entry limit.
    Size,
    /// A checkout about to be removed: a repository other than its own and its submodules
    /// keeps it.
    Checkout,
    /// A folder that is not a checkout: a repository at its root counts too.
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measured {
    pub bytes: Option<u64>,
    /// Why the folder must be kept.
    pub keep: Option<&'static str>,
}

impl Measured {
    fn kept(keep: &'static str) -> Self {
        Self {
            bytes: None,
            keep: Some(keep),
        }
    }
}

/// A network path: looking at one makes Windows sign in to its host.
fn is_network(path: &str) -> bool {
    path.starts_with("\\\\") || path.starts_with("//")
}

fn device(path: &Path) -> Option<u64> {
    Some(match file_id::get_file_id(path).ok()? {
        file_id::FileId::Inode { device_id, .. } => device_id,
        file_id::FileId::LowRes {
            volume_serial_number,
            ..
        } => u64::from(volume_serial_number),
        file_id::FileId::HighRes {
            volume_serial_number,
            ..
        } => volume_serial_number,
    })
}

/// pnpm's virtual store when it shares files with the store: removing it frees nothing.
fn shared_pnpm_store(root: &Path) -> Option<PathBuf> {
    let modules = root.join("node_modules");
    let text = std::fs::read_to_string(modules.join(".modules.yaml")).ok()?;
    let manifest: Option<serde_json::Value> = serde_json::from_str(&text).ok();
    let field = |key: &str| -> Option<String> {
        if let Some(manifest) = &manifest {
            return manifest[key].as_str().map(str::to_owned);
        }
        let line = text.lines().find_map(|line| {
            line.strip_prefix(key)
                .and_then(|rest| rest.strip_prefix(':'))
        })?;
        Some(line.trim().trim_matches(['"', '\'']).to_owned())
    };
    let store = field("storeDir")?;
    let virtual_dir = field("virtualStoreDir").unwrap_or_else(|| ".pnpm".to_owned());
    // An agent can write this file.
    if is_network(&store) || is_network(&virtual_dir) {
        return None;
    }
    let virtual_store = std::path::absolute(modules.join(virtual_dir)).ok()?;
    (device(Path::new(&store))? == device(&virtual_store)?).then_some(virtual_store)
}

/// What removing the file gives back: a shared hard link leaves its blocks in use.
#[cfg(unix)]
fn reclaimable(_path: &Path, metadata: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    if metadata.nlink() != 1 {
        0
    } else {
        metadata.blocks() * 512
    }
}

#[cfg(windows)]
fn reclaimable(path: &Path, metadata: &Metadata) -> u64 {
    let links = winapi_util::Handle::from_path_any(path)
        .and_then(|handle| winapi_util::file::information(&handle))
        .map_or(1, |information| information.number_of_links());
    if links > 1 { 0 } else { metadata.len() }
}

/// A gitfile whose target is missing holds no repository data.
fn is_dangling_gitfile(directory: &Path, name: &std::ffi::OsStr) -> bool {
    let path = directory.join(name);
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Ok(contents) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Some(target) = contents
        .trim_end_matches(['\r', '\n'])
        .strip_prefix("gitdir: ")
    else {
        return false;
    };
    !target.is_empty()
        && !is_network(target)
        && matches!(directory.join(target).try_exists(), Ok(false))
}

fn is_repository(names: &[std::ffi::OsString]) -> bool {
    let has = |marker: &str| names.iter().any(|name| name.eq_ignore_ascii_case(marker));
    has(".git") || (has("head") && has("objects") && has("refs"))
}

struct Walker {
    root: PathBuf,
    walk: Walk,
    git: Git,
    cancel: CancellationToken,
    runtime: Handle,
    /// Repositories that have their own checks: submodules.
    own: HashSet<PathBuf>,
    module_stores: Vec<PathBuf>,
}

impl Walker {
    /// A bare repository layout committed by the checkout, such as a test fixture, is its
    /// tracked content. Asked from the parent: Git inside the folder would open it.
    fn is_tracked_fixture(&self, directory: &Path, names: &[std::ffi::OsString]) -> bool {
        if self.walk != Walk::Checkout || names.iter().any(|n| n.eq_ignore_ascii_case(".git")) {
            return false;
        }
        let (Some(parent), Some(folder)) = (directory.parent(), directory.file_name()) else {
            return false;
        };
        let folder = folder.to_string_lossy();
        let markers: Vec<String> = names
            .iter()
            .filter_map(|name| name.to_str())
            .filter(|name| {
                ["head", "objects", "refs"]
                    .iter()
                    .any(|marker| name.eq_ignore_ascii_case(marker))
            })
            .map(|name| format!("{folder}/{name}"))
            .collect();
        let checks = Checks {
            git: &self.git,
            cancel: &self.cancel,
        };
        let list = |args: Vec<&str>, limit: usize| {
            let command = GitCommand::new("StorageCleanup.trackedBareFixture", parent)
                .args(["--literal-pathspecs", "ls-files", "-z"])
                .args(args)
                .max_output(limit)
                .fail_on_output_limit();
            self.runtime.block_on(checks.run(command))
        };
        let mut args = vec!["--"];
        args.extend(markers.iter().map(String::as_str));
        let (Ok(tracked), Ok(untracked)) = (
            list(args, 64 * 1024),
            // Without exclude rules this lists ignored files too.
            list(vec!["--others", "--", &folder], 1024),
        ) else {
            return false;
        };
        untracked.stdout.is_empty()
            && markers.iter().all(|marker| {
                tracked.stdout.split('\0').any(|file| {
                    file.strip_prefix(marker.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                })
            })
    }

    fn hides_repository(&self, directory: &Path, names: &[std::ffi::OsString]) -> bool {
        if !is_repository(names) || (self.walk == Walk::Checkout && directory == self.root) {
            return false;
        }
        if self.own.contains(&paths::key(directory))
            || self
                .module_stores
                .iter()
                .any(|store| paths::key(directory).starts_with(store))
        {
            return false;
        }
        let names: Vec<_> = names
            .iter()
            .filter(|name| {
                !(name.eq_ignore_ascii_case(".git") && is_dangling_gitfile(directory, name))
            })
            .cloned()
            .collect();
        is_repository(&names) && !self.is_tracked_fixture(directory, &names)
    }

    fn walk(&self, deadline: Option<Instant>) -> Measured {
        let skipped = shared_pnpm_store(&self.root);
        let mut pending = vec![self.root.clone()];
        let (mut entries, mut directories, mut bytes) = (1usize, 1usize, 0u64);
        let mut over = false;
        while let Some(directory) = pending.pop() {
            if self.cancel.is_cancelled() || deadline.is_some_and(|d| Instant::now() > d) {
                return Measured::kept(INCOMPLETE);
            }
            let shared = skipped
                .as_ref()
                .is_some_and(|store| directory.starts_with(store));
            if shared && self.walk == Walk::Size {
                continue;
            }
            // Only real directories are walked: a link must not lead the walk elsewhere.
            if files::dunce_canonicalize(&directory).ok().as_ref() != Some(&directory) {
                return Measured::kept(INCOMPLETE);
            }
            let Ok(listing) = std::fs::read_dir(&directory) else {
                return Measured::kept(INCOMPLETE);
            };
            let mut names = Vec::new();
            for entry in listing {
                let Ok(entry) = entry else {
                    return Measured::kept(INCOMPLETE);
                };
                let Ok(kind) = entry.file_type() else {
                    return Measured::kept(INCOMPLETE);
                };
                names.push(entry.file_name());
                if kind.is_dir() {
                    pending.push(entry.path());
                    directories += 1;
                } else if kind.is_file() && !shared && !over {
                    let Ok(metadata) = entry.metadata() else {
                        return Measured::kept(INCOMPLETE);
                    };
                    bytes += reclaimable(&entry.path(), &metadata);
                }
            }
            if self.walk != Walk::Size && self.hides_repository(&directory, &names) {
                return Measured::kept(NESTED);
            }
            if !shared && !over {
                entries += names.len();
                if entries > ENTRY_LIMIT {
                    over = true;
                    if self.walk == Walk::Size {
                        return Measured {
                            bytes: None,
                            keep: None,
                        };
                    }
                }
            }
            if over && directories > ENTRY_LIMIT {
                return Measured::kept(INCOMPLETE);
            }
        }
        Measured {
            bytes: (!over).then_some(bytes),
            keep: None,
        }
    }
}

/// Measures `folder`. Anything that cannot be read keeps it.
pub async fn measure(
    checks: Checks<'_>,
    folder: &Path,
    walk: Walk,
    deadline: Option<Instant>,
) -> Measured {
    let Ok(root) = files::dunce_canonicalize(folder) else {
        return Measured::kept(INCOMPLETE);
    };
    let mut own = HashSet::new();
    let mut module_stores = Vec::new();
    if walk == Walk::Checkout && root.join(".gitmodules").exists() {
        let command = GitCommand::new("StorageCleanup.nestedRepositories", &root)
            .args(["submodule", "foreach", "--recursive", "--quiet"])
            .arg("printf \"%s\\0\" \"$toplevel/$sm_path\"")
            .max_output(64 * 1024)
            .mark_truncation();
        let Ok(output) = checks.run(command).await else {
            return Measured::kept(INCOMPLETE);
        };
        if output.stdout_truncated || output.stderr_truncated {
            return Measured::kept(INCOMPLETE);
        }
        for submodule in output.stdout.split('\0').filter(|s| !s.is_empty()) {
            let submodule = Path::new(submodule);
            own.insert(paths::key(submodule));
            own.insert(paths::key(&submodule.join(".git")));
            module_stores.push(paths::key(&submodule.join(".git").join("modules")));
        }
    }
    let walker = Walker {
        root,
        walk,
        git: checks.git.clone(),
        cancel: checks.cancel.clone(),
        runtime: Handle::current(),
        own,
        module_stores,
    };
    tokio::task::spawn_blocking(move || walker.walk(deadline))
        .await
        .unwrap_or_else(|_| Measured::kept(INCOMPLETE))
}
