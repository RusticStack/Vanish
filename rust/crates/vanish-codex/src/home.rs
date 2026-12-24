//! One `CODEX_HOME` per account, sharing history with the main one.
//!
//! A shadow home links everything from the shared home except what belongs to one account,
//! so a thread can continue on another account. Codex alone writes and reads the login files;
//! this module only checks that `auth.json` is not a link and never opens it. These calls
//! block; run them off the async runtime.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::launch::Launch;

/// Directories Codex shares between accounts, created up front so they can be linked.
const SHARED_DIRECTORIES: [&str; 11] = [
    "sessions",
    "archived_sessions",
    "sqlite",
    "shell_snapshots",
    "worktrees",
    "skills",
    "plugins",
    "cache",
    "logs",
    "mcp-oauth-locks",
    "thread-writer-locks",
];
/// Entries each shadow home keeps for itself.
const LOCAL_ENTRIES: [&str; 4] = ["log", "memories", "tmp", ".DS_Store"];
/// Locks a shadow home may have created first; they guard shared state, so become links.
const REPLACEABLE: [&str; 3] = [
    "mcp-oauth-locks",
    "thread-writer-locks",
    ".sqlite-maintenance.lock",
];
/// Holds the account's login; a link would share it between accounts.
const AUTH_FILE: &str = "auth.json";
/// Codex accepts bundled plugins only from this path under `CODEX_HOME`.
const BUNDLED_MARKETPLACE: &str = "openai-bundled";

/// Where one Codex instance keeps its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeLayout {
    pub shared_home: PathBuf,
    /// The account's own home, when it has one.
    pub shadow_home: Option<PathBuf>,
    /// The configured home, when there is no shadow home and one was set.
    direct_home: Option<PathBuf>,
}

/// Why a shadow home could not be set up.
#[derive(Debug, thiserror::Error)]
pub enum HomeError {
    #[error("Codex shadow home filesystem operation '{operation}' failed for '{}'.", path.display())]
    FileSystem {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(
        "Codex shadow home path '{}' must be different from the shared home path '{}'.",
        shadow.display(),
        shared.display()
    )]
    PathConflict { shared: PathBuf, shadow: PathBuf },
    #[error(
        "Cannot create Codex shadow home entry '{entry}' because '{}' already exists and is not a symlink.",
        link.display()
    )]
    EntryConflict { entry: String, link: PathBuf },
    #[error(
        "Codex shadow home private entry '{AUTH_FILE}' at '{}' must be a real file, not a symlink.",
        path.display()
    )]
    SharedLogin { path: PathBuf },
}

fn failed<'a>(operation: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> HomeError + 'a {
    move |source| HomeError::FileSystem {
        operation,
        path: path.to_owned(),
        source,
    }
}

/// Makes a path absolute and removes `.` and `..` without touching the disk.
fn resolve(value: &str, user_home: &Path) -> PathBuf {
    let path = match value.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            user_home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(value),
    };
    let absolute = std::path::absolute(&path).unwrap_or(path);
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

impl HomeLayout {
    /// Resolves the configured `home` and `shadow_home`; both may be empty.
    pub fn new(home: &str, shadow_home: &str, user_home: &Path) -> Self {
        let configured = !home.trim().is_empty();
        let shared_home = if configured {
            resolve(home.trim(), user_home)
        } else {
            user_home.join(".codex")
        };
        let shadow_home = Some(shadow_home.trim())
            .filter(|path| !path.is_empty())
            .map(|path| resolve(path, user_home));
        let direct_home = (configured && shadow_home.is_none()).then(|| shared_home.clone());
        Self {
            shared_home,
            shadow_home,
            direct_home,
        }
    }

    /// The folder with the threads.
    pub fn shared_home(&self) -> &Path {
        &self.shared_home
    }

    /// Instances with the same key can continue each other's threads.
    pub fn continuation_key(&self) -> String {
        format!("codex:home:{}", self.shared_home.display())
    }

    /// Points a launch at this account's home.
    pub fn apply(&self, launch: &mut Launch) {
        let Some(shadow) = &self.shadow_home else {
            launch.home.clone_from(&self.direct_home);
            return;
        };
        launch.home = Some(shadow.clone());
        // A root `sqlite_home` in the shared config still wins, for every instance alike.
        let configured = launch
            .variable("CODEX_SQLITE_HOME")
            .is_some_and(|value| !value.to_string_lossy().trim().is_empty());
        if !configured {
            let shared = self.shared_home.to_string_lossy().into_owned();
            launch.env.push(("CODEX_SQLITE_HOME".to_owned(), shared));
        }
        // The shared config names the original home, so point bundled plugins at the link.
        let source = shadow
            .join(".tmp")
            .join("bundled-marketplaces")
            .join(BUNDLED_MARKETPLACE);
        let source = serde_json::Value::from(source.to_string_lossy().into_owned());
        let setting = format!("marketplaces.{BUNDLED_MARKETPLACE}.source={source}");
        let mut quoted = String::with_capacity(setting.len() + 2);
        for c in setting.chars() {
            if matches!(c, '"' | '\\' | '$' | '`') {
                quoted.push('\\');
            }
            quoted.push(c);
        }
        // User launch args come last so an explicit source still wins.
        launch.launch_args = format!("-c \"{quoted}\" {}", launch.launch_args)
            .trim_end()
            .to_owned();
    }

    /// Creates the shadow home and links the shared entries into it. Nothing to do without one.
    ///
    /// # Errors
    ///
    /// Returns [`HomeError`] when the home cannot be set up without losing or sharing data.
    pub fn materialize(&self) -> Result<(), HomeError> {
        let Some(shadow) = &self.shadow_home else {
            return Ok(());
        };
        let shared = &self.shared_home;
        if shared == shadow {
            return Err(HomeError::PathConflict {
                shared: shared.clone(),
                shadow: shadow.clone(),
            });
        }
        for directory in SHARED_DIRECTORIES
            .iter()
            .map(|name| shared.join(name))
            .chain([shadow.clone()])
        {
            fs::create_dir_all(&directory).map_err(failed("makeDirectory", &directory))?;
        }

        let mut entries: BTreeSet<String> = SHARED_DIRECTORIES.map(str::to_owned).into();
        entries.extend(names(shared)?.into_iter().filter(|name| {
            !is_private(name) && !LOCAL_ENTRIES.contains(&name.as_str()) && !is_sqlite(name)
        }));

        // Links left by an older layout would share what must stay private.
        for name in names(shadow)? {
            if (name != AUTH_FILE && is_private(&name)) || is_sqlite(&name) {
                let path = shadow.join(&name);
                if is_link(&path)? {
                    remove_link(&path).map_err(failed("remove", &path))?;
                }
            }
        }

        for name in entries.iter().filter(|name| !is_private(name)) {
            let linked = link(shared, shadow, name);
            match linked {
                // Without Developer Mode Windows refuses to link a file, and Codex then keeps
                // its own copy. The entry stays local instead of disabling the provider.
                Err(
                    HomeError::EntryConflict { .. }
                    | HomeError::FileSystem {
                        operation: "symlink",
                        ..
                    },
                ) if cfg!(windows) && !SHARED_DIRECTORIES.contains(&name.as_str()) => {}
                other => other?,
            }
        }

        let auth = shadow.join(AUTH_FILE);
        if is_link(&auth)? {
            return Err(HomeError::SharedLogin { path: auth });
        }
        Ok(())
    }
}

fn names(directory: &Path) -> Result<Vec<String>, HomeError> {
    fs::read_dir(directory)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
                .collect()
        })
        .map_err(failed("readDirectory", directory))
}

/// Files that belong to one account. Codex also writes `models_cache.<originator>.json`.
fn is_private(name: &str) -> bool {
    let partitioned_cache = name
        .strip_prefix("models_cache.")
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(|middle| !middle.is_empty() && !middle.contains('.'));
    matches!(name, AUTH_FILE | "auth.lock" | "models_cache.json") || partitioned_cache
}

/// Windows names `-wal` and `-shm` after the path opened, so a linked database would get a
/// second log. Shadow homes open the shared databases through `CODEX_SQLITE_HOME` instead.
fn is_sqlite(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["", "-wal", "-shm", "-journal"]
        .iter()
        .any(|suffix| name.ends_with(&format!(".sqlite{suffix}")))
}

/// Whether a symlink or junction is at `path`. Looks only at the directory entry.
fn is_link(path: &Path) -> Result<bool, HomeError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.file_type().is_symlink()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(failed("readLink", path)(error)),
    }
}

fn remove_link(path: &Path) -> io::Result<()> {
    // A directory link on Windows is removed as a directory, any other link as a file.
    fs::remove_file(path).or_else(|_| fs::remove_dir(path))
}

#[cfg(unix)]
fn create_link(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Windows refuses symlinks without Developer Mode, but a junction needs no privilege.
#[cfg(windows)]
fn create_link(target: &Path, link: &Path) -> io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};

    if target.is_dir() {
        symlink_dir(target, link).or_else(|_| junction::create(target, link))
    } else {
        symlink_file(target, link)
    }
}

fn link(shared: &Path, shadow: &Path, name: &str) -> Result<(), HomeError> {
    let target = shared.join(name);
    let link = shadow.join(name);
    let create = || create_link(&target, &link).map_err(failed("symlink", &link));
    let metadata = match fs::symlink_metadata(&link) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return create(),
        Err(error) => return Err(failed("readLink", &link)(error)),
    };
    if metadata.file_type().is_symlink() {
        let existing = fs::read_link(&link).map_err(failed("readLink", &link))?;
        if shadow.join(existing) != target {
            remove_link(&link).map_err(failed("remove", &link))?;
            create()?;
        }
        return Ok(());
    }
    if !REPLACEABLE.contains(&name) {
        return Err(HomeError::EntryConflict {
            entry: name.to_owned(),
            link,
        });
    }
    // Codex deletes a thread lock on release, so one left behind may still guard a live
    // writer. Keep the local directory until a later setup finds none.
    if name == "thread-writer-locks"
        && names(&link)?
            .iter()
            .any(|lock| lock.ends_with(".lock") && lock != ".coordination.lock")
    {
        return Ok(());
    }
    if metadata.is_dir() {
        fs::remove_dir_all(&link)
    } else {
        fs::remove_file(&link)
    }
    .map_err(failed("remove", &link))?;
    create()
}
