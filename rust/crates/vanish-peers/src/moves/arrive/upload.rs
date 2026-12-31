//! A generation is private until its receipt points at it. Changing that pointer and
//! the receipt in the same commit also covers a crash during replacement.

use std::io;
use std::path::{Path, PathBuf};

use tokio_util::task::TaskTracker;
use uuid::Uuid;
use vanish_core::model::Error;
use vanish_db::rusqlite::{Connection, params};

use super::{Arrivals, Reservation, Row, Source, Status, Trouble, row, status_of};
use crate::moves::retire;

#[derive(PartialEq, Eq)]
pub(super) struct Version {
    pub(super) stamp: i64,
    pub(super) generation: Option<String>,
}

impl Version {
    pub(super) fn of(row: &Row) -> Self {
        Self {
            stamp: row.updated_at,
            generation: row.upload.clone(),
        }
    }
}

pub(super) fn upload_name(id: &str, upload: Option<&str>) -> String {
    upload.map_or_else(
        || format!("in-{id}"),
        |generation| format!("part-{generation}"),
    )
}

pub(super) struct Upload {
    pub(super) path: PathBuf,
    generation: String,
    retire: Option<TaskTracker>,
}

impl Drop for Upload {
    fn drop(&mut self) {
        if let Some(tasks) = self.retire.take() {
            retire(&tasks, std::mem::take(&mut self.path));
        }
    }
}

impl Upload {
    fn keep(&mut self) {
        self.retire = None;
    }

    pub(super) async fn new(root: &Path, tasks: TaskTracker) -> io::Result<Self> {
        let generation = Uuid::new_v4().simple().to_string();
        let path = root.join(format!("part-{generation}"));
        tokio::fs::create_dir_all(root).await?;
        tokio::fs::create_dir(&path).await?;
        Ok(Self {
            path,
            generation,
            retire: Some(tasks),
        })
    }

    pub(super) async fn commit(
        mut self,
        arrivals: &Arrivals,
        id: &str,
        source: Source,
        previous: Option<Version>,
        reservation: Reservation,
    ) -> Result<Option<Status>, Trouble> {
        let store = arrivals.0.threads.env().store.clone();
        let generation = self.generation.clone();
        let id = id.to_owned();
        let tasks = arrivals.0.tasks.clone();
        // A dropped HTTP request must not remove the files while the writer is committing.
        arrivals
            .0
            .tasks
            .spawn(async move {
                let _reservation = reservation;
                let installed = store
                    .transact(move |tx| {
                        commit_upload(
                            tx.conn(),
                            &id,
                            &source,
                            &generation,
                            previous,
                            crate::now().epoch_millis(),
                        )
                    })
                    .await;
                let (status, retired) = match installed {
                    Ok(result) => result,
                    Err(error) => {
                        // The startup sweep can tell which generation survived an ambiguous commit.
                        self.keep();
                        return Err(error);
                    }
                };
                if status == Some(Status::Received) {
                    self.keep();
                    if let Some(old) = retired
                        && let Some(parent) = self.path.parent()
                        && Path::new(&old).components().count() == 1
                        && parent.join(&old) != self.path
                    {
                        retire(&tasks, parent.join(old));
                    }
                }
                Ok(status)
            })
            .await
            .map_err(|error| Trouble(error.to_string()))?
            .map_err(Trouble::from)
    }
}

/// Only acknowledge the exact body that won the race. A landing that already started
/// must still return its ownership receipt to the sender.
pub(super) fn commit_upload(
    conn: &Connection,
    id: &str,
    source: &Source,
    generation: &str,
    previous: Option<Version>,
    now: i64,
) -> Result<(Option<Status>, Option<String>), Error> {
    let receipt = row(conn, id)?;
    let current = receipt.as_ref().map(Version::of);
    let old = receipt
        .as_ref()
        .map(|row| upload_name(id, row.upload.as_deref()));
    let status = status_of(receipt);
    if current.is_some() && status != Status::Received {
        return Ok((Some(status), None));
    }
    if current != previous {
        return Ok((None, None));
    }
    // Two uploads may finish in one millisecond or across a clock adjustment.
    let stamp = current.map_or(now, |old| now.max(old.stamp.saturating_add(1)));
    conn.execute(
        "INSERT OR REPLACE INTO peer_moves
           (id, source_environment, source_thread, state, updated_at, upload)
         VALUES (?1, ?2, ?3, 'received', ?4, ?5)",
        params![
            id,
            source.environment_id.as_str(),
            source.thread_id.as_str(),
            stamp,
            generation
        ],
    )?;
    Ok((Some(Status::Received), old))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use tokio::sync::OnceCell;
    use vanish_contracts::{EnvironmentId, ThreadId};

    use super::super::{retained_uploads, sweep_once};
    use super::*;

    #[tokio::test]
    async fn a_cancelled_upload_retires_only_its_private_folder() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let tasks = TaskTracker::new();
        let old = Upload::new(dir.path(), tasks.clone()).await?;
        let older = old.path.clone();
        let mut current = Upload::new(dir.path(), tasks.clone()).await?;
        assert_ne!(older, current.path);
        std::fs::write(older.join("0"), b"retired")?;
        std::fs::write(current.path.join("0"), b"current")?;
        current.keep();
        let kept = current.path.clone();
        drop(current);
        drop(old);
        assert!(older.is_dir());
        tasks.close();
        tasks.wait().await;
        assert!(!older.exists());
        assert_eq!(std::fs::read(kept.join("0"))?, b"current");
        Ok(())
    }

    #[tokio::test]
    async fn only_the_committed_generation_survives_restart()
    -> Result<(), Box<dyn std::error::Error>> {
        let conn = Connection::open_in_memory()?;
        for step in crate::SCHEMA.steps {
            conn.execute_batch(step)?;
        }
        let source = Source {
            environment_id: EnvironmentId::new("desk").map_err(crate::invalid)?,
            label: "Desk".to_owned(),
            thread_id: ThreadId::new("thread-one").map_err(crate::invalid)?,
        };
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let old = root.join("in-move");
        let new = root.join("part-new");
        for path in [&old, &new] {
            std::fs::create_dir(path)?;
            std::fs::write(path.join("manifest.json"), b"keep")?;
        }
        conn.execute(
            "INSERT INTO peer_moves (id,source_environment,source_thread,state,updated_at)
               VALUES ('move','desk','thread-one','received',100)",
            [],
        )?;
        conn.execute_batch("BEGIN")?;
        let install = || {
            commit_upload(
                &conn,
                "move",
                &source,
                "new",
                Some(Version {
                    stamp: 100,
                    generation: None,
                }),
                101,
            )
        };
        assert_eq!(install()?.1.as_deref(), Some("in-move"));
        conn.execute_batch("ROLLBACK")?;
        assert_eq!(
            retained_uploads(&conn, 101)?,
            HashSet::from(["in-move".to_owned()])
        );
        assert_eq!(std::fs::read(old.join("manifest.json"))?, b"keep");
        assert_eq!(install()?.1.as_deref(), Some("in-move"));
        assert_eq!(std::fs::read(old.join("manifest.json"))?, b"keep");
        #[cfg(windows)]
        let busy = {
            use std::os::windows::fs::OpenOptionsExt as _;
            std::fs::File::options()
                .read(true)
                .share_mode(0)
                .open(old.join("manifest.json"))?
        };
        let restart = || async {
            let known = retained_uploads(&conn, 101)?;
            sweep_once(&OnceCell::new(), async { Ok((root.to_owned(), known)) }).await
        };
        restart().await?;
        assert_eq!(std::fs::read(new.join("manifest.json"))?, b"keep");
        #[cfg(windows)]
        drop(busy);
        restart().await?;
        assert!(!old.exists());
        assert_eq!(std::fs::read(new.join("manifest.json"))?, b"keep");
        Ok(())
    }
}
