//! Which version of its tables a file has, and how it gets the ones it lacks.
//!
//! Every applied step is recorded with a hash of its text. `user_version` counts them all, so a
//! file says how new it is before anything in it is read.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, TransactionBehavior};

use crate::Error;

/// The tables of one crate. Append steps; never change or remove one that has shipped: files that
/// have it are refused then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schema {
    pub owner: &'static str,
    /// SQL batches, applied once each and in order, each in a transaction of its own.
    pub steps: &'static [&'static str],
}

/// FNV-1a, blind to line ends and indentation. It finds changes, it does not protect.
fn hash(step: &str) -> i64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in step
        .split_whitespace()
        .flat_map(|word| word.bytes().chain(*b" "))
    {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    hash.cast_signed()
}

/// The hashes of the steps each owner has, in their order.
fn applied(connection: &Connection, path: &Path) -> Result<HashMap<String, Vec<i64>>, Error> {
    let count = |sql: &str| connection.query_row(sql, [], |row| row.get::<_, i64>(0));
    if count("SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\'")?
        == 0
    {
        return Ok(HashMap::new());
    }
    if count("SELECT count(*) FROM pragma_table_info('schema_steps') WHERE name = 'hash'")? == 0 {
        return Err(Error::OtherTables(path.to_owned()));
    }
    let mut statement =
        connection.prepare("SELECT owner, hash FROM schema_steps ORDER BY owner, step")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut found: HashMap<String, Vec<i64>> = HashMap::new();
    for row in rows {
        let (owner, hash) = row?;
        found.entry(owner).or_default().push(hash);
    }
    Ok(found)
}

fn version(connection: &Connection) -> rusqlite::Result<usize> {
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    // No program writes a negative one.
    Ok(usize::try_from(version).unwrap_or(usize::MAX))
}

fn beside(path: &Path, ending: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(ending);
    PathBuf::from(name)
}

/// Copies the whole file as it is now to `<file>.v<version>`.
fn copy(connection: &Connection, path: &Path, version: usize) -> Result<PathBuf, Error> {
    let (kept, unfinished) = (
        beside(path, &format!(".v{version}")),
        beside(path, ".copying"),
    );
    let made = (|| {
        for old in [&unfinished, &kept] {
            match std::fs::remove_file(old) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.to_string());
                }
                _ => {}
            }
        }
        connection
            .execute("VACUUM INTO ?1", [unfinished.to_string_lossy()])
            .map_err(|error| error.to_string())?;
        std::fs::rename(&unfinished, &kept).map_err(|error| error.to_string())
    })();
    made.map_err(Error::Copy)?;
    Ok(kept)
}

/// Removes the copies of earlier updates. One that stays costs only space.
fn forget_older(path: &Path, kept: &Path) {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.v", name.to_string_lossy());
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let numbered = name
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix))
            .is_some_and(|version| {
                !version.is_empty() && version.bytes().all(|byte| byte.is_ascii_digit())
            });
        if numbered && entry.path() != kept {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Applies the steps the file lacks. `all` says that nobody else has tables in it: then a file
/// with more is refused, and one with less is copied first.
pub(crate) fn update(
    connection: &mut Connection,
    path: &Path,
    schemas: &[Schema],
    all: bool,
) -> Result<(), Error> {
    let before = version(connection)?;
    let known: usize = schemas.iter().map(|schema| schema.steps.len()).sum();
    let newer = || Err(Error::Newer(path.to_owned()));
    if all && before > known {
        return newer();
    }
    let found = applied(connection, path)?;
    let of = |schema: &Schema| found.get(schema.owner).map_or(&[][..], Vec::as_slice);
    for schema in schemas {
        let has = of(schema);
        if has.len() > schema.steps.len() {
            return newer();
        }
        if schema
            .steps
            .iter()
            .zip(has)
            .any(|(step, has)| hash(step) != *has)
        {
            return Err(Error::OtherTables(path.to_owned()));
        }
    }
    if schemas
        .iter()
        .all(|schema| of(schema).len() == schema.steps.len())
    {
        return Ok(());
    }
    let kept = (all && before > 0)
        .then(|| copy(connection, path, before))
        .transpose()?;
    for schema in schemas {
        for (number, step) in schema.steps.iter().enumerate().skip(of(schema).len()) {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_steps (
                    owner TEXT, step INTEGER, hash INTEGER NOT NULL, PRIMARY KEY (owner, step)
                ) WITHOUT ROWID",
            )?;
            tx.execute_batch(step)?;
            tx.execute(
                "INSERT INTO schema_steps (owner, step, hash) VALUES (?1, ?2, ?3)",
                (schema.owner, number as i64, hash(step)),
            )?;
            let steps: i64 =
                tx.query_row("SELECT count(*) FROM schema_steps", [], |row| row.get(0))?;
            tx.pragma_update(None, "user_version", steps)?;
            tx.commit()?;
        }
    }
    if let Some(kept) = kept {
        forget_older(path, &kept);
    }
    Ok(())
}
