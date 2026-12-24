//! Messages put aside, with their attachments, kept on disk for all chats together.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use super::files::{Prepared, blocking, write_file};
use super::wire::{Reply, run};
use crate::{Client, CommandError, Id};

pub const MAX_STASHED: usize = 100;
const SNIPPET: usize = 90;
/// A larger file stays where it is and is only remembered.
const MAX_COPY: u64 = 50 * 1024 * 1024;
const FULL: &str = "100 prompts are put aside already. Take one back or delete one to make room.";

/// A message put aside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stashed {
    pub id: String,
    pub text: String,
    /// Epoch milliseconds.
    pub at: i64,
    #[serde(default)]
    pub files: Vec<Prepared>,
}

impl Stashed {
    /// The start of its text, on one line.
    #[must_use]
    pub fn snippet(&self) -> String {
        let words: Vec<&str> = self.text.split_whitespace().collect();
        let line = words.join(" ");
        if line.is_empty() {
            return match self.files.as_slice() {
                [file] => file.name.clone(),
                files => format!("{} files", files.len()),
            };
        }
        let cut: String = line.chars().take(SNIPPET).collect();
        if cut.len() < line.len() {
            format!("{}…", cut.trim_end())
        } else {
            cut
        }
    }
}

/// One change at a time: each reads the list, changes it and writes it back.
static CHANGING: Mutex<()> = Mutex::new(());

fn index(folder: &Path) -> PathBuf {
    folder.join("stash.json")
}

fn load(folder: &Path) -> Result<Vec<Stashed>, CommandError> {
    let failed = || told("The prompts put aside could not be read.");
    match fs::read(index(folder)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| failed()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => Err(failed()),
    }
}

fn save(folder: &Path, entries: &[Stashed]) -> Result<(), CommandError> {
    let bytes = serde_json::to_vec(entries).map_err(|_| told("The prompt could not be saved."))?;
    write_file(&index(folder), &bytes).map_err(|_| told("The prompt could not be saved."))
}

fn told(message: &str) -> CommandError {
    CommandError::Refused {
        tag: None,
        message: message.to_owned(),
    }
}

/// The folder of one message's own copies.
fn copies(folder: &Path, id: &str) -> PathBuf {
    folder.join("stash").join(id)
}

fn change<T>(
    folder: &Path,
    change: impl FnOnce(&mut Vec<Stashed>) -> Result<T, CommandError>,
) -> Result<(T, Vec<Stashed>), CommandError> {
    let _one = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
    let mut entries = load(folder)?;
    let result = change(&mut entries)?;
    save(folder, &entries)?;
    Ok((result, entries))
}

fn put(folder: &Path, text: String, files: Vec<Prepared>) -> Result<Vec<Stashed>, CommandError> {
    let id = crate::new_id();
    let own = copies(folder, &id);
    let ((), entries) = change(folder, |entries| {
        if entries.len() >= MAX_STASHED {
            return Err(told(FULL));
        }
        let mut kept = Vec::with_capacity(files.len());
        for mut file in files {
            if file.owned || file.size <= MAX_COPY {
                let name = file.path.extension().map_or_else(
                    || file.id.to_string(),
                    |extension| format!("{}.{}", file.id, extension.to_string_lossy()),
                );
                let path = own.join(name);
                fs::create_dir_all(&own)
                    .and_then(|()| fs::copy(&file.path, &path))
                    .map_err(|_| told(&format!("'{}' could not be put aside.", file.name)))?;
                file.path = path;
                file.owned = true;
            }
            kept.push(file);
        }
        entries.insert(
            0,
            Stashed {
                id: id.to_string(),
                text,
                at: crate::time::now().epoch_millis(),
                files: kept,
            },
        );
        Ok(())
    })
    .inspect_err(|_| {
        let _ = fs::remove_dir_all(&own);
    })?;
    Ok(entries)
}

fn take(
    folder: &Path,
    id: &str,
    into: Option<&Path>,
) -> Result<(Option<Stashed>, Vec<Stashed>), CommandError> {
    let own = copies(folder, id);
    let (taken, entries) = change(folder, |entries| {
        let at = entries.iter().position(|entry| *entry.id == *id);
        let mut entry = at.map(|at| entries.remove(at));
        if let (Some(entry), Some(into)) = (&mut entry, into) {
            fs::create_dir_all(into).map_err(|_| told("The files could not be taken back."))?;
            // A file that is gone since does not hold back the text.
            entry.files.retain_mut(|file| {
                if !file.owned {
                    return file.path.is_file();
                }
                let Some(name) = file.path.file_name() else {
                    return false;
                };
                let path = into.join(name);
                let moved = fs::copy(&file.path, &path).is_ok();
                file.path = path;
                moved
            });
        }
        Ok(entry)
    })?;
    let _ = fs::remove_dir_all(own);
    Ok((taken, entries))
}

/// The messages put aside, the newest first.
pub fn read_stash(client: &Client, folder: PathBuf) -> Reply<Vec<Stashed>> {
    run(client, move |_| blocking(move || load(&folder)))
}

/// Puts a message aside with copies of its files. Gives all of them.
pub fn put_aside(
    client: &Client,
    folder: PathBuf,
    text: String,
    files: Vec<Prepared>,
) -> Reply<Vec<Stashed>> {
    run(client, move |_| blocking(move || put(&folder, text, files)))
}

/// Takes one back. Its files go into the folder `into`; without one they are deleted.
pub fn take_back(
    client: &Client,
    folder: PathBuf,
    id: Id,
    into: Option<PathBuf>,
) -> Reply<(Option<Stashed>, Vec<Stashed>)> {
    run(client, move |_| {
        blocking(move || take(&folder, &id, into.as_deref()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composer::files::FileKind;

    #[test]
    fn a_message_comes_back_with_its_files_and_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("a.txt");
        fs::write(&source, "content").unwrap();
        let file = Prepared {
            id: "f".into(),
            name: "a.txt".to_owned(),
            kind: FileKind::File,
            mime: "text/plain".to_owned(),
            path: source.clone(),
            owned: false,
            size: 7,
            digest: None,
            window: None,
        };
        let long = "word ".repeat(40);
        put(folder.path(), "first".to_owned(), Vec::new()).unwrap();
        let all = put(folder.path(), long.clone(), vec![file]).unwrap();
        assert_eq!(all.len(), 2);
        assert!(all[0].snippet().ends_with('…') && all[0].snippet().chars().count() <= 91);
        fs::remove_file(source).unwrap();

        let files = folder.path().join("files");
        let (taken, left) = take(folder.path(), &all[0].id, Some(&files)).unwrap();
        let taken = taken.unwrap();
        assert_eq!(taken.text, long);
        assert_eq!(fs::read_to_string(&taken.files[0].path).unwrap(), "content");
        assert_eq!(left, load(folder.path()).unwrap());
        assert_eq!(left.len(), 1);
        assert!(!copies(folder.path(), &all[0].id).exists());
    }
}
