//! A move owns only the permanent files it created. Names come from the validated
//! upload again on recovery, never from a saved deletion path.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;
use vanish_assets::Assets;
use vanish_contracts::ThreadId;
use vanish_core::model::Error;
use vanish_core::store::moved::MovedMessage;
use vanish_db::rusqlite::{Connection, params};
use vanish_workspace::paths::file_identity;

use super::{
    Arrivals, Copies, Cut, Entry, Trouble, What, attachment_copies, id_of, is_sensible,
    moved_thread_id, read_manifest,
};

const CLAIMS: &str = "attachment-claims";

pub(super) struct Copy {
    pub(super) id: String,
    pub(super) path: PathBuf,
    pub(super) source: PathBuf,
    pub(super) bytes: u64,
}

impl Copy {
    fn matches(&self, len: u64) -> io::Result<bool> {
        let mut source = File::open(&self.source)?;
        let mut stored = File::open(&self.path)?;
        let mut left = len;
        let (mut original, mut received) = ([0; 8192], [0; 8192]);
        while left > 0 {
            let size = left.min(original.len() as u64) as usize;
            source.read_exact(&mut original[..size])?;
            stored.read_exact(&mut received[..size])?;
            if original[..size] != received[..size] {
                return Ok(false);
            }
            left -= size as u64;
        }
        Ok(true)
    }

    pub(super) fn missing(&self) -> io::Result<bool> {
        let info = fs::symlink_metadata(&self.source)?;
        if !info.is_file() || info.len() != self.bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match fs::symlink_metadata(&self.path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error),
            Ok(info)
                if info.is_file() && info.len() == self.bytes && self.matches(self.bytes)? =>
            {
                Ok(false)
            }
            Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        }
    }

    fn save(&self, claims: &mut File) -> io::Result<()> {
        let info = fs::symlink_metadata(&self.source)?;
        if !info.is_file() || info.len() != self.bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut source = File::open(&self.source)?;
        let mut destination = File::create_new(&self.path)?;
        let identity = file_identity(&self.path)?;
        // Even a partial copy after a power cut can be recognized by the next worker.
        if let Err(error) = writeln!(claims, "{} {identity}", self.id) {
            drop(destination);
            if file_identity(&self.path).is_ok_and(|current| current == identity) {
                let _ = fs::remove_file(&self.path);
            }
            return Err(error);
        }
        if io::copy(&mut source, &mut destination)? != self.bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    fn undo(&self, identity: Option<&str>, complete: bool) -> io::Result<()> {
        let info = match fs::symlink_metadata(&self.path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            info => info?,
        };
        if !info.is_file() || info.len() > self.bytes || (complete && info.len() != self.bytes) {
            return Ok(());
        }
        let source = match fs::symlink_metadata(&self.source) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            info => info?,
        };
        if !source.is_file() || source.len() != self.bytes {
            return Ok(());
        }
        // Earlier versions renamed finished copies into place without recording an
        // identity. Require an exact match and check for replacement during comparison.
        let current = file_identity(&self.path)?;
        if identity.is_none_or(|saved| saved == current)
            && self.matches(info.len())?
            && file_identity(&self.path)? == current
        {
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

fn rollback(files: &[Copy], claims: Option<&str>) -> io::Result<()> {
    let Some(claims) = claims else {
        for copy in files {
            copy.undo(None, true)?;
        }
        return Ok(());
    };
    let saved = claims
        .lines()
        .filter_map(|line| line.split_once(' '))
        .collect::<HashMap<_, _>>();
    let complete = claims.ends_with("complete\n");
    for copy in files {
        if let Some(identity) = saved.get(copy.id.as_str()) {
            copy.undo(Some(identity), complete)?;
        }
    }
    Ok(())
}

pub(super) fn save(folder: &Path, copies: &Copies, cancel: &CancellationToken) -> io::Result<()> {
    fs::create_dir_all(&copies.folder)?;
    let mut claims = File::create_new(folder.join(CLAIMS))?;
    for copy in &copies.files {
        if cancel.is_cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        copy.save(&mut claims)?;
    }
    writeln!(claims, "complete")
}

fn referenced(conn: &Connection, thread: &ThreadId) -> Result<bool, Error> {
    let segment = vanish_workspace::attachments::thread_segment(thread.as_str())
        .ok_or_else(|| crate::invalid("invalid attachment owner"))?;
    // A reference in another chat or a tool result also keeps this import's files.
    // Only an interrupted copy needs this check. It runs on a reader.
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads WHERE id = ?1)
           OR EXISTS(SELECT 1 FROM messages WHERE body LIKE ?2)
           OR EXISTS(SELECT 1 FROM items WHERE body LIKE ?2)
           OR EXISTS(SELECT 1 FROM records WHERE body LIKE ?2)",
        params![thread.as_str(), format!("%{segment}-%")],
        |row| row.get(0),
    )?)
}

pub(super) async fn undo(arrivals: &Arrivals, cut: &Cut) -> Result<(), Error> {
    let folder = arrivals.folder(cut);
    let path = folder.join(CLAIMS);
    let claims = match tokio::fs::read_to_string(&path).await {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if cut.upload.is_some() || cut.worktree.is_none() {
                return Ok(());
            }
            None
        }
        result => Some(result.map_err(crate::invalid)?),
    };
    let legacy = claims.is_none();
    let thread = cut
        .thread_id
        .clone()
        .and_then(|id| ThreadId::new(id).ok())
        .ok_or_else(|| crate::invalid("missing attachment owner"))?;
    let check = thread.clone();
    let keep = arrivals
        .0
        .threads
        .env()
        .store
        .read(move |conn| referenced(conn, &check))
        .await?;
    if !keep {
        let id = cut.id.clone();
        let assets = arrivals.0.assets.clone();
        tokio::task::spawn_blocking(move || {
            let bytes = match fs::read(folder.join("manifest.json")) {
                Err(error) if legacy && error.kind() == io::ErrorKind::NotFound => return Ok(()),
                result => result.map_err(crate::invalid)?,
            };
            let mut manifest = read_manifest(&bytes).map_err(|why| crate::invalid(why.0))?;
            if moved_thread_id(&manifest.source, &id).as_ref() != Some(&thread)
                || !is_sensible(&manifest)
            {
                return Err(crate::invalid("invalid attachment manifest"));
            }
            if let Some(copies) = plan(
                &assets,
                &thread,
                &folder,
                &manifest.files,
                &mut manifest.messages,
            )
            .map_err(|why| crate::invalid(why.0))?
            {
                rollback(&copies.files, claims.as_deref()).map_err(crate::invalid)?;
            }
            Ok::<_, Error>(())
        })
        .await
        .map_err(crate::invalid)??;
    }
    if !legacy {
        tokio::fs::remove_file(path).await.map_err(crate::invalid)?;
    }
    Ok(())
}

pub(super) fn plan(
    assets: &Assets,
    thread: &ThreadId,
    folder: &Path,
    files: &[Entry],
    messages: &mut [MovedMessage],
) -> Result<Option<Copies>, Trouble> {
    let parts: HashMap<_, _> = files
        .iter()
        .enumerate()
        .filter_map(|(index, file)| match &file.what {
            What::Attachment { id } => Some((id.as_str(), index)),
            _ => None,
        })
        .collect();
    attachment_copies(messages, |attachment| {
        let (taken, destination) = assets.received_attachment(thread, attachment)?;
        let part = parts.get(id_of(attachment))?;
        Some((taken, destination, folder.join(part.to_string())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(root: &Path) -> Copy {
        Copy {
            id: "local".to_owned(),
            path: root.join("assets/local.txt"),
            source: root.join("0"),
            bytes: 5,
        }
    }

    #[test]
    fn interrupted_copies_are_taken_back_or_reused_without_another_allocation()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let copy = file(root);
        fs::write(&copy.source, b"hello")?;
        assert!(copy.missing()?);
        let copies = Copies {
            folder: root.join("assets"),
            bytes: copy.bytes,
            files: vec![file(root)],
        };
        save(root, &copies, &CancellationToken::new())?;
        drop(copies);
        let claims = fs::read_to_string(root.join(CLAIMS))?;
        assert_eq!(fs::read(&copy.path)?, b"hello");
        assert!(!copy.missing()?);
        let files = std::slice::from_ref(&copy);
        rollback(files, Some("unrelated 0:1\ncomplete\n"))?;
        rollback(files, Some("local 0:1\ncomplete\n"))?;
        assert_eq!(fs::read(&copy.path)?, b"hello");
        rollback(files, Some(&claims))?;
        rollback(files, Some(&claims))?;
        assert!(copy.missing()?);
        fs::remove_file(root.join(CLAIMS))?;
        let retry = Copies {
            folder: root.join("assets"),
            bytes: copy.bytes,
            files: vec![file(root)],
        };
        save(root, &retry, &CancellationToken::new())?;
        assert_eq!(fs::read(&copy.path)?, b"hello");
        Ok(())
    }

    #[test]
    fn a_changed_attachment_is_never_overwritten_or_removed() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let copy = file(root);
        fs::create_dir(root.join("assets"))?;
        fs::write(&copy.source, b"hello")?;
        let mut claims = File::create_new(root.join(CLAIMS))?;
        copy.save(&mut claims)?;
        let identity = file_identity(&copy.path)?;
        fs::write(&copy.path, b"world")?;
        copy.undo(Some(&identity), true)?;
        copy.undo(None, true)?;
        assert!(copy.missing().is_err());
        assert!(copy.save(&mut claims).is_err());
        assert_eq!(fs::read(&copy.path)?, b"world");
        fs::write(&copy.path, b"hel")?;
        copy.undo(Some(&identity), true)?;
        assert_eq!(fs::read(&copy.path)?, b"hel");
        copy.undo(None, true)?;
        assert_eq!(fs::read(&copy.path)?, b"hel");
        copy.undo(Some(&identity), false)?;
        assert!(!copy.path.exists());
        fs::write(&copy.path, b"hello")?;
        rollback(std::slice::from_ref(&copy), None)?;
        assert!(!copy.path.exists());
        Ok(())
    }

    #[test]
    fn even_a_reference_in_another_chat_protects_the_bytes() -> Result<(), Error> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE threads(id TEXT);
             CREATE TABLE items(body TEXT);
             CREATE TABLE messages(body TEXT);
             CREATE TABLE records(body TEXT);",
        )?;
        let thread = ThreadId::new("thread:import:abcdef").map_err(crate::invalid)?;
        assert!(!referenced(&conn, &thread)?);
        conn.execute(
            "INSERT INTO messages VALUES ('thread-import-abcdef-id')",
            [],
        )?;
        assert!(referenced(&conn, &thread)?);
        conn.execute("DELETE FROM messages", [])?;
        conn.execute("INSERT INTO threads VALUES (?1)", [thread.as_str()])?;
        assert!(referenced(&conn, &thread)?);
        Ok(())
    }
}
