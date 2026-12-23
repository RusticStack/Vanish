//! Writing files that are never half written, and following links to where a write belongs.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// Follows the links at `path`, a dangling one included, so a file that does not exist yet is
/// still created where the link points.
///
/// # Errors
/// If a link cannot be read, or the links loop.
pub fn resolve_link(path: &Path) -> io::Result<PathBuf> {
    let mut current = std::path::absolute(path)?;
    for _ in 0..40 {
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let target = std::fs::read_link(&current)?;
                let parent = current.parent().unwrap_or(&current);
                let parent = real_or_same(parent);
                current = parent.join(target);
            }
            Ok(_) => return Ok(current),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("too many symbolic links"))
}

/// The real path, or `path` itself when it has none.
#[must_use]
pub fn real_or_same(path: &Path) -> PathBuf {
    dunce_canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `canonicalize` without the `\\?\` prefix Windows adds, which other programs do not read.
///
/// # Errors
/// If the path does not exist or cannot be resolved.
pub fn dunce_canonicalize(path: &Path) -> io::Result<PathBuf> {
    let real = std::fs::canonicalize(path)?;
    if cfg!(windows)
        && let Some(text) = real.to_str()
    {
        if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{share}")));
        }
        if let Some(plain) = text.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(plain));
        }
    }
    Ok(real)
}

/// Replaces the file at `path` (or the one it links to) in one step, keeping its mode; a new
/// file is readable by its owner only.
///
/// # Errors
/// If the file cannot be written or moved into place.
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    let target = resolve_link(path)?;
    let directory = target
        .parent()
        .ok_or_else(|| io::Error::other("the file has no folder"))?;
    std::fs::create_dir_all(directory)?;
    let mut file = tempfile::Builder::new()
        .prefix("vanish-write-")
        .suffix(".tmp")
        .tempfile_in(directory)?;
    file.write_all(contents)?;
    #[cfg(unix)]
    if let Ok(metadata) = std::fs::metadata(&target) {
        file.as_file().set_permissions(metadata.permissions())?;
    }
    file.as_file().sync_all()?;
    let mut attempts = 0;
    loop {
        match file.persist(&target) {
            Ok(_) => break,
            // Windows refuses while a scanner or an editor holds the target open for a moment.
            Err(failed)
                if cfg!(windows)
                    && attempts < 20
                    && failed.error.kind() == io::ErrorKind::PermissionDenied
                    && !std::fs::metadata(&target).is_ok_and(|m| m.permissions().readonly()) =>
            {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
                file = failed.file;
            }
            Err(failed) => return Err(failed.error),
        }
    }
    #[cfg(unix)]
    std::fs::File::open(directory)?.sync_all()?;
    Ok(())
}

/// JSON that may hold comments and trailing commas, as a hand edited file does.
///
/// # Errors
/// If it is not JSON.
pub fn parse_lenient(text: &str) -> serde_json::Result<Value> {
    serde_json::from_str(&vanish_workspace::project::strip_lenient_json(text))
}

/// Two-space JSON with a trailing newline.
///
/// # Errors
/// If the value cannot be written as JSON.
pub fn pretty_json<T: serde::Serialize>(value: &T) -> serde_json::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}
