//! The store every other part keeps its data in: one SQLite file, one writer, a few readers.
//!
//! Each crate owns its tables and hands [`Database::migrate`] a [`Schema`]. [`OwnerLock`]
//! keeps a second server out of the same data folder.

mod lock;

use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

pub use lock::{LockError, OwnerLock};
pub use rusqlite;
pub use rusqlite::Transaction;

const READERS: u32 = 4;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Keeps the write-ahead log from staying as large as its biggest burst.
const JOURNAL_SIZE_LIMIT: i64 = 128 * 1024 * 1024;
const STATEMENT_CACHE: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "The T3 Code database at {path} is damaged or is not a SQLite database, so T3 Code cannot \
         start. To recover, quit T3 Code, then move that file and any -wal and -shm files next to \
         it out of the folder, or replace them with a backup. T3 Code creates a new database on the \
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
    #[error("The database holds newer \"{owner}\" tables than this version of T3 Code knows.")]
    NewerSchema { owner: &'static str },
    #[error("The database is closed.")]
    Closed,
    #[error("A database task stopped before it finished.")]
    Task,
}

/// The tables of one crate. Append steps; never change or remove one that has shipped.
#[derive(Debug, Clone, Copy)]
pub struct Schema {
    pub owner: &'static str,
    /// SQL batches, applied once each and in order.
    pub steps: &'static [&'static str],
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
            }),
        })
    }

    /// Applies the steps of `schema` that this database has not seen yet.
    pub async fn migrate(&self, schema: Schema) -> Result<(), Error> {
        self.write(move |tx| {
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_steps (
                    owner TEXT PRIMARY KEY, applied INTEGER NOT NULL
                )",
            )?;
            let applied: usize = tx
                .query_row(
                    "SELECT applied FROM schema_steps WHERE owner = ?1",
                    [schema.owner],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
                .map_or(0, |applied| usize::try_from(applied).unwrap_or(usize::MAX));
            let Some(pending) = schema.steps.get(applied..) else {
                return Err(Error::NewerSchema {
                    owner: schema.owner,
                });
            };
            for step in pending {
                tx.execute_batch(step)?;
            }
            tx.execute(
                "INSERT INTO schema_steps (owner, applied) VALUES (?1, ?2)
                 ON CONFLICT (owner) DO UPDATE SET applied = excluded.applied",
                (schema.owner, schema.steps.len() as i64),
            )?;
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
