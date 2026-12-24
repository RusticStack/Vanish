//! The files of a chat without a project, which has a folder and no repository.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use vanish_workspace::paths;

use super::What;

const MAX_ENTRIES: usize = 10_000;
pub(super) const MAX_BYTES: u64 = 50 * 1024 * 1024;

const TOO_LARGE: &str = "The No project folder exceeds the move limit of 50 MiB or 10,000 entries.";
const UNSUPPORTED: &str = "A No project move cannot include links or special files.";
const UNREADABLE: &str = "Could not read the No project folder.";
const UNSAFE: &str = "The No project folder could not be unpacked safely.";
const NAMES: &str = "The destination cannot preserve all file names in this folder. Check for names that differ only by case.";

/// A file or folder that goes along.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Found {
    pub(super) what: What,
    pub(super) path: PathBuf,
    pub(super) size: u64,
}

fn is_left_behind(name: &str) -> bool {
    name == "node_modules" || name == ".env" || name.starts_with(".env.")
}

fn is_invalid(name: &str) -> bool {
    name.is_empty()
        || name == "."
        || name == ".."
        || name.eq_ignore_ascii_case(".git")
        || name.contains(['\\', '/', ':', '\0'])
}

#[cfg(unix)]
fn is_executable(found: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    found.permissions().mode() & 0o100 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &fs::Metadata) -> bool {
    false
}

/// What of `folder` goes along: all but what `.gitignore` files exclude, dependencies and
/// secrets. `root` is the folder that all such chats have theirs in.
pub(super) fn list(root: &Path, folder: Option<&Path>) -> Result<Vec<Found>, String> {
    let own = folder.filter(|folder| {
        let is_folder = fs::symlink_metadata(folder).is_ok_and(|found| found.is_dir());
        folder.parent() == Some(root) && is_folder
    });
    let Some(folder) = own else {
        return Err("This thread needs its own No project folder to move.".to_owned());
    };
    let unreadable = |error: &dyn std::fmt::Display| {
        tracing::warn!(%error, "could not read a folder to move");
        UNREADABLE.to_owned()
    };
    let walk = WalkBuilder::new(folder)
        .standard_filters(false)
        .git_ignore(true)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|entry| !is_left_behind(&entry.file_name().to_string_lossy()))
        .build();
    let mut found = Vec::new();
    let mut bytes = 0;
    for entry in walk {
        let entry = entry.map_err(|error| unreadable(&error))?;
        let relative = entry
            .path()
            .strip_prefix(folder)
            .map_err(|error| unreadable(&error))?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        let names: Option<Vec<&str>> = relative.iter().map(|name| name.to_str()).collect();
        let path = names.as_ref().map(|names| names.join("/"));
        let Some(path) = path.filter(|_| !names.iter().flatten().any(|name| is_invalid(name)))
        else {
            return Err(format!(
                "Cannot move \"{}\". No project moves exclude Git repositories and names with colons or backslashes.",
                relative.display()
            ));
        };
        let metadata = entry.metadata().map_err(|error| unreadable(&error))?;
        let (what, size) = if metadata.is_dir() {
            (What::Folder { path }, 0)
        } else if metadata.is_file() {
            let executable = is_executable(&metadata);
            (What::File { path, executable }, metadata.len())
        } else {
            return Err(UNSUPPORTED.to_owned());
        };
        bytes += size;
        if bytes > MAX_BYTES || found.len() == MAX_ENTRIES {
            return Err(TOO_LARGE.to_owned());
        }
        found.push(Found {
            what,
            path: entry.into_path(),
            size,
        });
    }
    Ok(found)
}

/// Whether a path from another computer stays inside the folder it is put in.
fn is_safe(path: &str) -> bool {
    path.split('/').all(|name| !is_invalid(name)) && !paths::has_unsafe_name(path)
}

fn put(folder: &Path, what: &What, from: &Path) -> io::Result<()> {
    match what {
        What::Folder { path } => fs::create_dir_all(folder.join(path)),
        What::File { path, executable } => {
            let target = folder.join(path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = fs::File::create_new(&target)?;
            io::copy(&mut fs::File::open(from)?, &mut file)?;
            set_executable(&file, *executable)
        }
        What::Bundle | What::Attachment { .. } => Ok(()),
    }
}

#[cfg(unix)]
fn set_executable(file: &fs::File, executable: bool) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    if executable {
        file.set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn set_executable(_: &fs::File, _: bool) -> io::Result<()> {
    Ok(())
}

/// Puts what [`list`] found into an empty folder. The text of the error is for the user.
pub(super) fn place(folder: &Path, entries: &[(What, PathBuf)]) -> Result<(), String> {
    let mut wanted: Vec<&str> = Vec::new();
    for (what, _) in entries {
        if let What::File { path, .. } | What::Folder { path } = what {
            if !is_safe(path) {
                return Err(UNSAFE.to_owned());
            }
            wanted.push(path);
        }
    }
    for (what, from) in entries {
        put(folder, what, from).map_err(|error| {
            // A name that is taken already differs from the other only in what this disk ignores.
            if error.kind() == io::ErrorKind::AlreadyExists {
                return NAMES.to_owned();
            }
            tracing::warn!(%error, ?what, "could not unpack a moved file");
            UNSAFE.to_owned()
        })?;
    }
    let mut there: Vec<String> = Vec::new();
    for entry in WalkBuilder::new(folder).standard_filters(false).build() {
        let entry = entry.map_err(|_| UNSAFE.to_owned())?;
        if let Ok(relative) = entry.path().strip_prefix(folder) {
            let names: Vec<_> = relative.iter().map(|name| name.to_string_lossy()).collect();
            there.push(names.join("/"));
        }
    }
    there.retain(|path| !path.is_empty());
    there.sort_unstable();
    wanted.sort_unstable();
    if there == wanted {
        Ok(())
    } else {
        Err(NAMES.to_owned())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn paths_of(found: &[Found]) -> Vec<String> {
        let mut paths: Vec<String> = found
            .iter()
            .filter_map(|found| match &found.what {
                What::File { path, .. } | What::Folder { path } => Some(path.clone()),
                _ => None,
            })
            .collect();
        paths.sort();
        paths
    }

    #[test]
    fn a_folder_arrives_as_it_was_without_secrets_and_dependencies() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("chat");
        fs::create_dir_all(folder.join("node_modules/x")).unwrap();
        fs::create_dir_all(folder.join("empty")).unwrap();
        fs::create_dir_all(folder.join("notes")).unwrap();
        for (name, text) in [
            (".env", "secret"),
            (".env.local", "secret"),
            ("node_modules/x/index.js", "x"),
            (".gitignore", "*.log\n"),
            ("run.log", "x"),
            ("notes/a.md", "a"),
            (".hidden", "h"),
        ] {
            fs::write(folder.join(name), text).unwrap();
        }
        let found = list(root.path(), Some(&folder)).unwrap();
        let expected = [".gitignore", ".hidden", "empty", "notes", "notes/a.md"];
        assert_eq!(paths_of(&found), expected);

        let there = tempfile::tempdir().unwrap();
        let entries: Vec<_> = found
            .into_iter()
            .map(|found| (found.what, found.path))
            .collect();
        place(there.path(), &entries).unwrap();
        assert_eq!(
            fs::read_to_string(there.path().join("notes/a.md")).unwrap(),
            "a"
        );
        assert!(there.path().join("empty").is_dir());
    }

    #[test]
    fn refuses_what_it_cannot_carry() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("chat");
        fs::create_dir_all(folder.join("sub/.git")).unwrap();
        let error = list(root.path(), Some(&folder)).unwrap_err();
        assert!(error.starts_with("Cannot move \"sub"), "{error}");
        assert!(list(root.path(), Some(root.path())).is_err());
        assert!(list(root.path(), None).is_err());
    }

    #[test]
    fn nothing_is_written_outside_the_folder() {
        let there = tempfile::tempdir().unwrap();
        let source = there.path().join("source");
        fs::write(&source, "x").unwrap();
        let folder = there.path().join("chat");
        fs::create_dir(&folder).unwrap();
        for path in [
            "../out",
            "/out",
            "a/../../out",
            "C:/out",
            "a\\b",
            ".git/config",
            "",
        ] {
            let what = What::File {
                path: path.to_owned(),
                executable: false,
            };
            assert_eq!(
                place(&folder, &[(what, source.clone())]),
                Err(UNSAFE.to_owned()),
                "{path}"
            );
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    }
}
