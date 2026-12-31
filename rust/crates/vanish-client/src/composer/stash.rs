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
    /// Once the files are copied, only this draft may finish taking them back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restoring: Option<Transfer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Transfer {
    target: String,
    generation: String,
    /// Byte offset of the restored text in the field. The same words elsewhere do not count.
    insert_at: usize,
}

/// The stash remains the owner until the field and the file journal have both been saved.
#[derive(Debug)]
pub struct TakenBack {
    pub generation: String,
    pub text: String,
    pub files: Vec<Prepared>,
    pub missing: Vec<String>,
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
                copy_file(&file, &path)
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
                restoring: None,
            },
        );
        Ok(())
    })
    .inspect_err(|_| {
        let _ = fs::remove_dir_all(&own);
    })?;
    Ok(entries)
}

fn copy_file(file: &Prepared, path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let partial = path.with_file_name(format!("{}.partial", crate::new_id()));
    let result = (|| {
        let mut source = fs::File::open(&file.path)?;
        let mut copy = fs::File::create(&partial)?;
        if std::io::copy(&mut source, &mut copy)? != file.size
            || copy.metadata()?.len() != file.size
        {
            return Err(std::io::Error::other("Incomplete attachment copy"));
        }
        copy.sync_all()?;
        drop(copy);
        fs::rename(&partial, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(partial);
    }
    result
}

fn take(
    folder: &Path,
    id: &str,
    into: &Path,
    target: String,
    before: &str,
) -> Result<TakenBack, CommandError> {
    let (taken, _) = change(folder, |entries| {
        let entry = entries
            .iter_mut()
            .find(|entry| entry.id == id)
            .ok_or_else(|| told("The prompt is gone."))?;
        if entry
            .restoring
            .as_ref()
            .is_some_and(|transfer| transfer.target != target)
        {
            return Err(told(
                "Finish taking this prompt back in its original draft first.",
            ));
        }
        let applied = entry.restoring.as_ref().filter(|transfer| {
            before
                .get(transfer.insert_at..)
                .is_some_and(|tail| tail.starts_with(&entry.text))
        });
        let prefix = before.trim_end();
        let insert_at = applied.map_or_else(
            || {
                if prefix.is_empty() {
                    0
                } else {
                    prefix.len() + 2
                }
            },
            |transfer| transfer.insert_at,
        );
        let mut files = Vec::new();
        let mut missing = Vec::new();
        for mut file in entry.files.clone() {
            if file.owned {
                let failed = || {
                    told(&format!(
                        "'{}' could not be restored. The prompt is still in the stash.",
                        file.name
                    ))
                };
                let name = file.path.file_name().ok_or_else(failed)?;
                let path = into.join(format!("{id}-{}", name.to_string_lossy()));
                copy_file(&file, &path).map_err(|_| failed())?;
                file.path = path;
            } else if !file.path.is_file() {
                missing.push(file.name);
                continue;
            }
            files.push(file);
        }
        let text = if applied.is_some() {
            String::new()
        } else {
            entry.text.clone()
        };
        let generation = crate::new_id().to_string();
        entry.restoring = Some(Transfer {
            target,
            generation: generation.clone(),
            insert_at,
        });
        Ok(TakenBack {
            generation,
            text,
            files,
            missing,
        })
    })?;
    Ok(taken)
}

fn remove(
    folder: &Path,
    id: &str,
    transfer: Option<(String, String)>,
) -> Result<Vec<Stashed>, CommandError> {
    let (removed, entries) = change(folder, |entries| {
        let Some(at) = entries.iter().position(|entry| entry.id == id) else {
            return Ok(false);
        };
        let entry = &entries[at];
        if let Some((target, generation)) = transfer {
            if !entry.restoring.as_ref().is_some_and(|transfer| {
                transfer.target == target && transfer.generation == generation
            }) {
                return Err(told(
                    "The destination draft changed. Take the prompt back again.",
                ));
            }
            if entry.files.iter().any(|file| file.owned) {
                let kept = super::kept::load(folder)?;
                let saved = kept.get(&target);
                let durable = |file: &Prepared| {
                    saved.is_some_and(|draft| {
                        draft.files.iter().any(|copy| {
                            copy.id == file.id
                                && copy.owned
                                && copy.path != file.path
                                && fs::metadata(&copy.path).is_ok_and(|m| m.len() == file.size)
                        })
                    })
                };
                if !entry.files.iter().filter(|file| file.owned).all(durable) {
                    return Err(told(
                        "The draft's files have not been saved. The prompt is still in the stash.",
                    ));
                }
            }
        }
        entries.remove(at);
        Ok(true)
    })?;
    if removed {
        let _ = fs::remove_dir_all(copies(folder, id));
    }
    Ok(entries)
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

/// Copies files and reserves a single destination across restarts.
pub fn take_back(
    client: &Client,
    folder: PathBuf,
    id: Id,
    into: PathBuf,
    target: String,
    before: String,
) -> Reply<TakenBack> {
    run(client, move |_| {
        blocking(move || take(&folder, &id, &into, target, &before))
    })
}

/// Acknowledges a saved transfer, or deletes the prompt by explicit request.
pub fn remove_stashed(
    client: &Client,
    folder: PathBuf,
    id: Id,
    restored: Option<(String, String)>,
) -> Reply<Vec<Stashed>> {
    run(client, move |_| {
        blocking(move || remove(&folder, &id, restored))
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
        let taken = take(folder.path(), &all[0].id, &files, "chat".into(), "").unwrap();
        assert_eq!(taken.text, long);
        assert_eq!(fs::read_to_string(&taken.files[0].path).unwrap(), "content");
        let draft = crate::composer::Unsent {
            files: taken.files,
            ..Default::default()
        };
        fs::write(
            folder.path().join("unsent.json"),
            serde_json::to_vec(&serde_json::json!({"chat": draft})).unwrap(),
        )
        .unwrap();
        let left = remove(
            folder.path(),
            &all[0].id,
            Some(("chat".into(), taken.generation)),
        )
        .unwrap();
        assert_eq!(left, load(folder.path()).unwrap());
        assert_eq!(left.len(), 1);
        assert!(!copies(folder.path(), &all[0].id).exists());
    }

    #[test]
    fn a_failed_copy_or_draft_save_keeps_the_entire_prompt_across_restarts() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let file = |id: &str| {
            let path = folder.join(format!("{id}.txt"));
            fs::write(&path, id).unwrap();
            Prepared {
                id: id.into(),
                name: format!("{id}.txt"),
                kind: FileKind::File,
                mime: "text/plain".into(),
                path,
                owned: true,
                size: id.len() as u64,
                digest: None,
                window: None,
            }
        };
        let mut external = file("external");
        external.owned = false;
        external.size = MAX_COPY + 1;
        let all = put(
            folder,
            "unsent".into(),
            vec![file("a"), file("b"), external],
        )
        .unwrap();
        for name in ["a.txt", "b.txt", "external.txt"] {
            fs::remove_file(folder.join(name)).unwrap();
        }
        let id = &all[0].id;
        let into = folder.join("files");
        let denied = into.join(format!("{id}-b.txt"));
        fs::create_dir_all(&denied).unwrap();
        let retry = || take(folder, id, &into, "target".into(), "an unsent draft");
        assert!(retry().is_err());
        assert_eq!(load(folder).unwrap(), all);
        fs::remove_dir(&denied).unwrap();
        let staged = retry().unwrap();
        assert_eq!(staged.text, "unsent");
        assert_eq!(staged.missing, ["external.txt"]);
        assert!(take(folder, id, &into, "another".into(), "").is_err());
        let transfer = ("target".into(), staged.generation.clone());
        assert!(remove(folder, id, Some(transfer.clone())).is_err());
        let after = load(folder).unwrap().remove(0);
        assert_eq!(after.text, "unsent");
        assert_eq!(fs::read(&after.files[0].path).unwrap(), b"a");
        assert_eq!(fs::read(&after.files[1].path).unwrap(), b"b");
        let resumed = retry().unwrap();
        assert_eq!(resumed.text, "unsent");
        let applied = take(
            folder,
            id,
            &into,
            "target".into(),
            "an unsent draft\n\nunsent and more",
        )
        .unwrap();
        assert!(applied.text.is_empty());
        assert_ne!(resumed.generation, staged.generation);
        assert_eq!(resumed.files, staged.files);
        let draft = crate::composer::Unsent {
            files: resumed.files,
            ..Default::default()
        };
        fs::write(
            folder.join("unsent.json"),
            serde_json::to_vec(&serde_json::json!({"target": draft})).unwrap(),
        )
        .unwrap();
        assert!(remove(folder, id, Some(transfer)).is_err());
        let transfer = ("target".into(), applied.generation);
        assert!(
            remove(folder, id, Some(transfer.clone()))
                .unwrap()
                .is_empty()
        );
        assert!(remove(folder, id, Some(transfer)).unwrap().is_empty());
        assert!(retry().is_err());
        assert_eq!(fs::read(&staged.files[0].path).unwrap(), b"a");
        assert_eq!(fs::read(&staged.files[1].path).unwrap(), b"b");
    }
}
