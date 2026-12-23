//! Project roots and the relative paths clients name inside them.

use std::fs;
use std::io;

use crate::paths;

#[derive(Debug, thiserror::Error)]
pub enum RootError {
    #[error("Workspace root does not exist: {0}")]
    NotExists(String),
    #[error("Failed to create workspace root: {0}")]
    CreateFailed(String, #[source] io::Error),
    #[error("Failed to stat workspace root '{path}' during '{phase}'.")]
    StatFailed {
        path: String,
        phase: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("Workspace root is not a directory: {0}")]
    NotDirectory(String),
}

#[derive(Debug, thiserror::Error)]
#[error("Workspace file path must be relative to the project root: {relative_path}")]
pub struct PathOutsideRoot {
    pub relative_path: String,
}

/// Turns what a user typed into the root of a project, optionally creating it.
pub fn normalize_root(
    root: &str,
    home: &str,
    create_if_missing: bool,
) -> Result<String, RootError> {
    let expanded = paths::expand_home(root, home);
    let normalized = paths::absolute(&expanded).map_err(|source| RootError::StatFailed {
        path: expanded.clone(),
        phase: "validate-existing",
        source,
    })?;
    let stat = |phase| match fs::metadata(&normalized) {
        Ok(info) => Ok(Some(info)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(RootError::StatFailed {
            path: normalized.clone(),
            phase,
            source,
        }),
    };
    let mut info = stat("validate-existing")?;
    if info.is_none() && create_if_missing {
        fs::create_dir_all(&normalized)
            .map_err(|source| RootError::CreateFailed(normalized.clone(), source))?;
        info = stat("verify-created")?;
    }
    match info {
        None => Err(RootError::NotExists(normalized)),
        Some(info) if !info.is_dir() => Err(RootError::NotDirectory(normalized)),
        Some(_) => Ok(normalized),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub absolute: String,
    /// With `/` separators.
    pub relative: String,
}

/// Joins a client's relative path to `root`, refusing one that names anything but
/// something strictly inside it.
pub fn resolve_within(root: &str, relative_path: &str) -> Result<Resolved, PathOutsideRoot> {
    let outside = || PathOutsideRoot {
        relative_path: relative_path.to_owned(),
    };
    if paths::is_absolute(relative_path)
        || paths::has_unsafe_name(relative_path)
        || relative_path.contains('\0')
    {
        return Err(outside());
    }
    let root = paths::absolute(root).map_err(|_| outside())?;
    let absolute = paths::resolve(&root, relative_path);
    match paths::relative_within(&root, &absolute) {
        Some(relative) if !relative.is_empty() => Ok(Resolved { absolute, relative }),
        _ => Err(outside()),
    }
}
