//! The data folder and everything in it (`config.ts`).
//!
//! The Rust server has a folder of its own, `~/.vanish` (or `VANISH_HOME`). It never takes one
//! that belongs to, holds or lies inside a T3 Code or Orca install.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::files;

/// Names the data folder. `T3CODE_HOME` is deliberately not read.
pub const HOME_ENV: &str = "VANISH_HOME";
pub const DEFAULT_FOLDER: &str = ".vanish";

#[derive(Debug, thiserror::Error)]
pub enum DataFolderError {
    #[error(
        "{folder} cannot be the data folder: it is, holds or is inside {foreign}, which belongs to another program."
    )]
    Foreign { folder: String, foreign: String },
    #[error("The data folder {folder} must be an absolute path.")]
    Relative { folder: String },
    #[error("Failed to prepare the data folder {folder}: {source}")]
    Io { folder: String, source: io::Error },
}

/// Folders other programs own. Nothing here is opened, moved or cleaned.
#[derive(Debug, Clone)]
pub struct ForeignFolders(Vec<PathBuf>);

impl ForeignFolders {
    #[must_use]
    pub fn detect(home: &Path, env: &dyn Fn(&str) -> Option<OsString>) -> Self {
        let mut folders = vec![home.join(".t3"), home.join(".orca")];
        if let Some(other) = env("T3CODE_HOME").filter(|value| !value.is_empty()) {
            folders.push(PathBuf::from(other));
        }
        for variable in ["APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME"] {
            let Some(base) = env(variable).filter(|value| !value.is_empty()) else {
                continue;
            };
            for name in ["orca", "t3code", "T3 Code"] {
                folders.push(PathBuf::from(&base).join(name));
            }
        }
        if !cfg!(windows) {
            for name in ["orca", "t3code", "T3 Code"] {
                folders.push(home.join(".config").join(name));
            }
        }
        Self(folders)
    }

    /// The foreign folder `path` is or lies inside, links resolved.
    #[must_use]
    pub fn containing(&self, path: &Path) -> Option<&Path> {
        let path = key(path);
        self.0
            .iter()
            .find(|foreign| path.starts_with(key(foreign)))
            .map(PathBuf::as_path)
    }

    /// The foreign folder `path` is, lies inside or holds.
    #[must_use]
    pub fn touching(&self, path: &Path) -> Option<&Path> {
        let path = key(path);
        self.0
            .iter()
            .find(|foreign| {
                let foreign = key(foreign);
                path.starts_with(&foreign) || foreign.starts_with(&path)
            })
            .map(PathBuf::as_path)
    }
}

/// A path for comparing: its nearest existing ancestor resolved, and folded where the file
/// system ignores case. Never opened.
#[must_use]
pub fn key(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = absolute.as_path();
    let mut rest = Vec::new();
    let real = loop {
        match files::dunce_canonicalize(existing) {
            Ok(real) => break real,
            Err(_) => match (existing.parent(), existing.file_name()) {
                (Some(parent), Some(name)) => {
                    rest.push(name.to_owned());
                    existing = parent;
                }
                _ => break existing.to_path_buf(),
            },
        }
    };
    let joined = rest.iter().rev().fold(real, |path, name| path.join(name));
    if cfg!(windows) {
        PathBuf::from(joined.to_string_lossy().to_lowercase())
    } else {
        joined
    }
}

/// Whether `path` is `root` or lies inside it.
#[must_use]
pub fn inside(root: &Path, path: &Path) -> bool {
    key(path).starts_with(key(root))
}

/// The data folder: the given one, else `VANISH_HOME`, else `~/.vanish`.
///
/// # Errors
/// If it is relative or belongs to another program.
pub fn base_dir(
    explicit: Option<&Path>,
    home: &Path,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<PathBuf, DataFolderError> {
    let folder = match explicit {
        Some(path) => path.to_path_buf(),
        None => env(HOME_ENV)
            .filter(|value| !value.is_empty())
            .map_or_else(|| home.join(DEFAULT_FOLDER), PathBuf::from),
    };
    if !folder.is_absolute() {
        return Err(DataFolderError::Relative {
            folder: folder.display().to_string(),
        });
    }
    if let Some(foreign) = ForeignFolders::detect(home, env).touching(&folder) {
        return Err(DataFolderError::Foreign {
            folder: folder.display().to_string(),
            foreign: foreign.display().to_string(),
        });
    }
    Ok(folder)
}

/// Every path the server derives from its data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPaths {
    pub base_dir: PathBuf,
    pub state_dir: PathBuf,
    pub db_path: PathBuf,
    pub keybindings_path: PathBuf,
    pub settings_path: PathBuf,
    pub provider_status_cache_dir: PathBuf,
    pub worktrees_dir: PathBuf,
    /// Folders of threads without a project.
    pub scratch_dir: PathBuf,
    pub workflows_dir: PathBuf,
    pub worktree_checkout_cache_dir: PathBuf,
    pub attachments_dir: PathBuf,
    pub browser_artifacts_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub server_trace_path: PathBuf,
    pub provider_logs_dir: PathBuf,
    pub provider_event_log_path: PathBuf,
    pub terminal_logs_dir: PathBuf,
    pub environment_id_path: PathBuf,
    pub runtime_state_path: PathBuf,
    pub secrets_dir: PathBuf,
}

impl DataPaths {
    #[must_use]
    pub fn new(base_dir: PathBuf) -> Self {
        let state_dir = base_dir.join("userdata");
        let logs_dir = state_dir.join("logs");
        let provider_logs_dir = logs_dir.join("provider");
        let caches = base_dir.join("caches");
        Self {
            db_path: state_dir.join("statev2.sqlite"),
            keybindings_path: state_dir.join("keybindings.json"),
            settings_path: state_dir.join("settings.json"),
            worktrees_dir: base_dir.join("worktrees"),
            scratch_dir: base_dir.join("scratch"),
            workflows_dir: base_dir.join("workflows"),
            worktree_checkout_cache_dir: caches.join("worktree-checkouts"),
            attachments_dir: state_dir.join("attachments"),
            browser_artifacts_dir: state_dir.join("browser-artifacts"),
            server_trace_path: logs_dir.join("server.trace.ndjson"),
            provider_event_log_path: provider_logs_dir.join("events.log"),
            terminal_logs_dir: logs_dir.join("terminals"),
            environment_id_path: state_dir.join("environment-id"),
            runtime_state_path: state_dir.join("server-runtime.json"),
            secrets_dir: state_dir.join("secrets"),
            provider_status_cache_dir: caches,
            provider_logs_dir,
            logs_dir,
            state_dir,
            base_dir,
        }
    }

    /// Creates the folders, keeps the state folder to its owner and drops uploads nobody claimed.
    ///
    /// # Errors
    /// If a folder cannot be created.
    pub fn ensure(&self) -> Result<(), DataFolderError> {
        let error = |source| DataFolderError::Io {
            folder: self.base_dir.display().to_string(),
            source,
        };
        for directory in [
            &self.state_dir,
            &self.logs_dir,
            &self.provider_logs_dir,
            &self.terminal_logs_dir,
            &self.attachments_dir,
            &self.browser_artifacts_dir,
            &self.worktrees_dir,
            &self.workflows_dir,
            &self.provider_status_cache_dir,
        ] {
            std::fs::create_dir_all(directory).map_err(error)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&self.state_dir, std::fs::Permissions::from_mode(0o700))
                .map_err(error)?;
        }
        let attachments = self.attachments_dir.to_string_lossy();
        vanish_workspace::attachments::Attachments::new(&attachments)
            .map_err(error)?
            .sweep(SystemTime::now());
        Ok(())
    }
}
