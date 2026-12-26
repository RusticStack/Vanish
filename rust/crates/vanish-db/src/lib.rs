//! The store every other part keeps its data in: one SQLite file, one writer, a few readers.
//!
//! Each crate owns its tables and describes them in a [`Schema`]; [`Database::update`] applies them. [`OwnerLock`]
//! keeps a second server out of the same data folder.

mod lock;
mod versions;

use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, TransactionBehavior};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

pub use lock::{LockError, OwnerLock};
pub use rusqlite;
pub use rusqlite::Transaction;
pub use versions::Schema;

const READERS: u32 = 4;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Keeps the write-ahead log from staying as large as its biggest burst.
const JOURNAL_SIZE_LIMIT: i64 = 128 * 1024 * 1024;
const STATEMENT_CACHE: usize = 64;
/// Shared OS page cache mapping (up to 256 MiB) avoids duplicating page caches across readers.
const MMAP_SIZE: i64 = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "The Vanish database at {path} is damaged or is not a SQLite database, so Vanish cannot \
         start. To recover, quit Vanish, then move that file and any -wal and -shm files next to \
         it out of the folder, or replace them with a backup. Vanish creates a new database on the \
         next start."
    )]
    Damaged { path: String },
    #[error("Failed to open the database at {path}: {source}")]
    Open {
        path: String,
        source: rusqlite::Error,
    },
    #[error("Database query failed: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "The data in {} was last used by a newer version of Vanish, so this version leaves it alone. \
         Update Vanish, or start it with another folder.",
        .0.display()
    )]
    Newer(PathBuf),
    #[error("{}", other_tables(.0))]
    OtherTables(PathBuf),
    #[error("The database was not updated, because it could not be copied first: {0}")]
    Copy(String),
    #[error("The database is closed.")]
    Closed,
    #[error("A database task stopped before it finished.")]
    Task,
}

/// Only a build from before the first release makes such a file.
fn other_tables(path: &Path) -> String {
    if cfg!(debug_assertions) {
        let folder = path.parent().unwrap_or(path);
        return format!(
            "The data in {} was made by an earlier development build with other tables. Delete this \
             folder and start again.",
            folder.display()
        );
    }
    format!(
        "The database at {} was made by an unfinished version of Vanish and cannot be used. Quit \
         Vanish, then move that file and any -wal and -shm files next to it out of the folder. \
         Vanish creates a new database on the next start.",
        path.display()
    )
}

/// A handle to the open database. Clones share the same connections.
#[derive(Clone)]
pub struct Database {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    writer: Arc<AsyncMutex<Option<Connection>>>,
    permits: Arc<Semaphore>,
    idle: Mutex<Vec<Connection>>,
    /// Schemas already applied or confirmed present on this open database.
    verified: Mutex<Vec<Schema>>,
}

impl Database {
    /// Opens or creates the database file. The folder must exist.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, Error> {
        let path = path.into();
        let writer = open_writer(&path).map_err(|source| open_error(&path, source))?;
        Ok(Self {
            inner: Arc::new(Inner {
                path,
                writer: Arc::new(AsyncMutex::new(Some(writer))),
                permits: Arc::new(Semaphore::new(READERS as usize)),
                idle: Mutex::new(Vec::new()),
                verified: Mutex::new(Vec::new()),
            }),
        })
    }

    /// Brings the file to the version of this program: `schemas` are all that have tables in it.
    /// A file that lacks steps is copied beside itself first, and the last such copy is kept.
    pub async fn update(&self, schemas: &'static [Schema]) -> Result<(), Error> {
        self.bring(schemas.to_vec(), true).await
    }

    /// Applies the steps of `schema` that the file lacks. Nothing to do after [`Self::update`].
    pub async fn migrate(&self, schema: Schema) -> Result<(), Error> {
        if !self.inner.permits.is_closed() && lock(&self.inner.verified).contains(&schema) {
            return Ok(());
        }
        self.bring(vec![schema], false).await
    }

    async fn bring(&self, schemas: Vec<Schema>, all: bool) -> Result<(), Error> {
        let mut writer = Arc::clone(&self.inner.writer).lock_owned().await;
        let inner = Arc::clone(&self.inner);
        blocking(move || {
            let connection = writer.as_mut().ok_or(Error::Closed)?;
            versions::update(connection, &inner.path, &schemas, all)?;
            let mut verified = lock(&inner.verified);
            for schema in schemas {
                if !verified.contains(&schema) {
                    verified.push(schema);
                }
            }
            Ok(())
        })
        .await
    }

    /// Runs `work` on the only writing connection inside one transaction, committed when it
    /// returns `Ok` and rolled back otherwise. Writes run one at a time, in call order. Once
    /// started it finishes even if the caller stops waiting.
    pub async fn write<T, E, F>(&self, work: F) -> Result<T, E>
    where
        F: FnOnce(&Transaction<'_>) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        let mut writer = Arc::clone(&self.inner.writer).lock_owned().await;
        blocking(move || {
            let connection = writer.as_mut().ok_or(Error::Closed)?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(Error::from)?;
            let value = work(&transaction)?;
            transaction.commit().map_err(Error::from)?;
            Ok(value)
        })
        .await
    }

    /// Runs `work` on a reading connection that sees one consistent snapshot.
    pub async fn read<T, E, F>(&self, work: F) -> Result<T, E>
    where
        F: FnOnce(&Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        let permit = Arc::clone(&self.inner.permits)
            .acquire_owned()
            .await
            .map_err(|_| Error::Closed)?;
        let inner = Arc::clone(&self.inner);
        blocking(move || {
            let _permit = permit;
            let idle = lock(&inner.idle).pop();
            let mut connection = match idle {
                Some(connection) => connection,
                None => {
                    open_reader(&inner.path).map_err(|source| open_error(&inner.path, source))?
                }
            };
            let outcome = match connection.transaction() {
                Ok(snapshot) => work(&snapshot),
                Err(error) => Err(Error::from(error).into()),
            };
            lock(&inner.idle).push(connection);
            outcome
        })
        .await
    }

    /// Finishes running work, moves the write-ahead log into the database file and closes it, so
    /// that the one file is a complete copy. Later calls fail with [`Error::Closed`].
    pub async fn close(&self) -> Result<(), Error> {
        let mut writer = Arc::clone(&self.inner.writer).lock_owned().await;
        let Some(connection) = writer.take() else {
            return Ok(());
        };
        // Every permit means no reader is busy; closing then refuses new ones.
        let all = self
            .inner
            .permits
            .acquire_many(READERS)
            .await
            .map_err(|_| Error::Closed)?;
        self.inner.permits.close();
        drop(all);
        let readers = std::mem::take(&mut *lock(&self.inner.idle));
        blocking(move || {
            drop(readers);
            connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
            connection.close().map_err(|(_, error)| Error::from(error))
        })
        .await
    }
}

async fn blocking<T, E>(work: impl FnOnce() -> Result<T, E> + Send + 'static) -> Result<T, E>
where
    T: Send + 'static,
    E: From<Error> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(outcome) => outcome,
        Err(_) => Err(Error::Task.into()),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn display(path: &Path) -> impl Display {
    path.display()
}

fn open_error(path: &Path, source: rusqlite::Error) -> Error {
    let path = display(path).to_string();
    match source.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => Error::Damaged { path },
        _ => Error::Open { path, source },
    }
}

fn prepare(connection: &Connection) -> rusqlite::Result<()> {
    connection.busy_timeout(BUSY_TIMEOUT)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    connection.pragma_update(None, "temp_store", "MEMORY")?;
    connection.pragma_update(None, "mmap_size", MMAP_SIZE)?;
    connection.set_prepared_statement_cache_capacity(STATEMENT_CACHE);
    Ok(())
}

fn open_writer(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;
    prepare(&connection)?;
    let pages: i64 = connection.query_row("PRAGMA page_count", [], |row| row.get(0))?;
    if pages == 0 {
        // Only takes effect before the first table exists and before the log is turned on.
        connection.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    }
    connection.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    connection
        .pragma_update_and_check(None, "journal_size_limit", JOURNAL_SIZE_LIMIT, |_| Ok(()))?;
    Ok(connection)
}

fn open_reader(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;
    prepare(&connection)?;
    connection.pragma_update(None, "query_only", true)?;
    Ok(connection)
}
