//! The folders a project tracks beside its own.

use std::collections::HashSet;
use std::fs;

use vanish_contracts::ProjectTrackedFolder;
use vanish_workspace::{folders, paths};

const ADDED_MAX: usize = 128;

fn real_or(path: &str) -> String {
    paths::real_path(path).unwrap_or_else(|_| path.to_owned())
}

pub(crate) fn is_directory(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|info| info.is_dir())
}

/// What a project at `root` tracks once `added` is checked: the repositories found inside it and
/// those folders. Only one that is not in `known` has to exist, since one tracked before may have
/// gone missing. The error is the rule that was broken. Blocks.
pub(crate) fn checked(
    root: &str,
    home: &str,
    added: Vec<ProjectTrackedFolder>,
    known: &[ProjectTrackedFolder],
) -> Result<Vec<ProjectTrackedFolder>, String> {
    // Compared by what a link points at, so an alias cannot pass for another folder.
    let real_root = real_or(root);
    let mut folders = Vec::new();
    let mut seen = HashSet::new();
    for folder in added {
        if folder.discovered == Some(true) {
            continue;
        }
        if !paths::is_absolute(&folder.path) {
            return Err(format!(
                "Tracked folder '{}' must be an absolute path.",
                folder.path
            ));
        }
        let path = resolved(&folder.path);
        let real = real_or(&path);
        if paths::is_within(&path, root) || paths::is_within_real(&real, &real_root) {
            return Err(if path == root || real == real_root {
                "The project's own folder is always part of it; track other folders.".to_owned()
            } else {
                format!("Tracked folder '{path}' contains the project's own folder.")
            });
        }
        if !seen.insert(real) {
            return Err(format!("Tracked folder '{path}' is listed twice."));
        }
        folders.push(ProjectTrackedFolder {
            path,
            name: folder.name,
            discovered: None,
        });
    }
    if folders.len() > ADDED_MAX {
        return Err(format!(
            "A project tracks at most {ADDED_MAX} added folders; {} were given.",
            folders.len()
        ));
    }
    let is_known = |path: &str| known.iter().any(|folder| folder.path == path);
    if let Some(missing) = folders
        .iter()
        .find(|folder| !is_known(&folder.path) && !is_directory(&folder.path))
    {
        return Err(format!(
            "'{}' is not a folder on this machine.",
            missing.path
        ));
    }
    Ok(folders::merge(folders::discover(root, home), &folders))
}

pub(crate) fn resolved(path: &str) -> String {
    paths::absolute(path).unwrap_or_else(|_| path.to_owned())
}
