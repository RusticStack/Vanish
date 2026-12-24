//! Skills on disk, for the programs that do not list them with their files.

pub(crate) mod antigravity;
pub(crate) mod claude;
mod frontmatter;
#[cfg(test)]
mod tests;

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

/// A file as text; a missing or unreadable one is none.
fn text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
}

fn json(path: &Path) -> Option<Value> {
    serde_json::from_str(&text(path)?).ok()
}

/// A path without `.` and `..`, without asking the disk.
fn tidy(path: &Path) -> PathBuf {
    let mut tidy = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                tidy.pop();
            }
            part => tidy.push(part),
        }
    }
    tidy
}

fn resolve(base: &Path, path: impl AsRef<Path>) -> PathBuf {
    tidy(&base.join(path))
}
