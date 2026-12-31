//! Both startup and a live request can find a claim without its worker.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{fs, io};

use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use vanish_core::model::Error;
use vanish_workspace::paths::file_identity;

use super::claim::{self, Action, Request as Purpose};
use super::{Arrivals, Cut, copies, is_move_id, retained_uploads};

impl Arrivals {
    pub(super) async fn worker(
        &self,
        id: &str,
        purpose: Purpose,
        cancel: &CancellationToken,
    ) -> Result<(), Error> {
        if !is_move_id(id) {
            return Err(crate::invalid("invalid move receipt"));
        }
        let move_id = id.to_owned();
        let action = self
            .0
            .threads
            .env()
            .store
            .transact(move |tx| claim::next(tx.conn(), &move_id, purpose))
            .await?;
        match action {
            Action::Done => {}
            Action::Apply(cut) => self.bring_down(&cut, cancel).await?,
            Action::Finish(cut) => self.finish(&cut).await?,
            Action::Undo(cut) => self.take_back(&cut, purpose == Purpose::Withdraw).await?,
            Action::Retire(cut) => self.forget_files(&cut),
        }
        Ok(())
    }

    pub(super) async fn interrupted(&self) -> Result<(PathBuf, HashSet<String>), Error> {
        let store = &self.0.threads.env().store;
        let open = store
            .read(|conn| {
                let mut statement = conn
                    .prepare("SELECT id FROM peer_moves WHERE state IN ('landing', 'imported')")?;
                let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .await?;
        for id in open {
            if let Err(error) = self.worker(&id, Purpose::Recover, &self.0.stop).await {
                // A busy file must not strand every other transfer. Keep the receipt and
                // its generation for a later request to this move.
                tracing::warn!(%error, move_id = id, "move recovery is still pending");
            }
        }
        let now = crate::now().epoch_millis();
        let known = store
            .transact(move |tx| retained_uploads(tx.conn(), now))
            .await?;
        Ok((self.0.host.moves_dir(), known))
    }

    async fn take_back(&self, cut: &Cut, withdraw: bool) -> Result<(), Error> {
        if let Some(path) = &cut.worktree {
            let check = path.clone();
            let owned = self
                .0
                .threads
                .env()
                .store
                .read(move |conn| claim::another_owner(conn, &check))
                .await?;
            if !owned {
                match (&cut.repo_root, &cut.identity) {
                    (Some(root), _) => {
                        self.0
                            .git
                            .discard(Path::new(root), Path::new(path), &cut.id)
                            .await;
                    }
                    (None, Some(identity)) => {
                        finish_folder(PathBuf::from(path), identity.clone(), false).await
                    }
                    (None, None) => {
                        tracing::warn!(path, "keeping an unmarked folder of an older move")
                    }
                }
            }
        }
        copies::undo(self, cut).await?;
        if self.release_claim(&cut.id, withdraw).await? && withdraw {
            self.forget_files(cut);
        }
        Ok(())
    }

    pub(super) async fn release_claim(&self, id: &str, withdraw: bool) -> Result<bool, Error> {
        let id = id.to_owned();
        self.0
            .threads
            .env()
            .store
            .transact(move |tx| claim::recovered(tx.conn(), &id, withdraw))
            .await
    }
}

fn marker(token: Uuid) -> String {
    format!(".vanish-landing-{}", token.simple())
}

// Linux may reuse an inode as soon as its folder is deleted. Keep a second proof
// inside this particular folder until its chat is durable.
pub(super) fn claim_folder(folder: &Path) -> io::Result<(String, String)> {
    if !fs::symlink_metadata(folder)?.is_dir() || fs::read_dir(folder)?.next().is_some() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let token = Uuid::new_v4();
    let name = marker(token);
    let identity = file_identity(folder)?;
    fs::File::create_new(folder.join(&name))?;
    Ok((format!("{identity}/{token}"), name))
}

pub(super) async fn finish_folder(folder: PathBuf, identity: String, committed: bool) {
    let result = tokio::task::spawn_blocking(move || {
        let Some((original, token)) = identity.split_once('/') else {
            return Ok(());
        };
        let Ok(token) = Uuid::parse_str(token) else {
            return Ok(());
        };
        if !fs::symlink_metadata(&folder)?.is_dir() || file_identity(&folder)? != original {
            return Ok(());
        }
        let marker = folder.join(marker(token));
        let proof = fs::symlink_metadata(&marker)?;
        if !proof.is_file() || proof.len() != 0 {
            return Ok(());
        }
        if committed {
            fs::remove_file(marker)?;
        } else {
            fs::remove_dir_all(folder)?;
        }
        Ok::<_, io::Error>(())
    })
    .await;
    if let Err(error) = result.map_err(io::Error::other).and_then(|result| result)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "could not finish the folder of a move");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_reused_scratch_path_is_not_the_same_folder() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("No project");
        std::fs::create_dir(&path)?;
        let (original, _) = claim_folder(&path)?;
        std::fs::rename(&path, root.path().join("original"))?;
        std::fs::create_dir(&path)?;
        let (current, _) = claim_folder(&path)?;
        std::fs::write(path.join("note"), b"mine")?;
        finish_folder(path.clone(), original, false).await;
        assert_eq!(std::fs::read(path.join("note"))?, b"mine");
        finish_folder(path.clone(), current, false).await;
        assert!(!path.exists());
        Ok(())
    }

    #[tokio::test]
    async fn a_matching_file_id_alone_cannot_authorize_scratch_cleanup() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let folder = root.path().join("No project");
        fs::create_dir(&folder)?;
        let (old, _) = claim_folder(&folder)?;
        finish_folder(folder.clone(), old.clone(), true).await;
        let (new, name) = claim_folder(&folder)?;
        fs::write(folder.join("note"), b"keep this")?;
        finish_folder(folder.clone(), old, false).await;
        assert!(folder.join(&name).is_file());
        finish_folder(folder.clone(), new.clone(), true).await;
        assert!(!folder.join(&name).exists());
        finish_folder(folder.clone(), new, false).await;
        assert_eq!(fs::read(folder.join("note"))?, b"keep this");
        Ok(())
    }
}
