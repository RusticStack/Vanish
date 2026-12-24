//! What a person reads when a command could not be done.

use vanish_core::model::Error;
use vanish_db::rusqlite;

/// Advice for what a person can repair; SQLite's own words help nobody.
fn advice(code: i32) -> &'static str {
    // The low byte is the kind, the rest its detail.
    match code & 0xff {
        5 => {
            "The database of the Vanish server is busy (SQLITE_BUSY). Wait a moment, then retry. If this keeps happening, look for another program that uses the server's data folder."
        }
        6 => {
            "The database of the Vanish server is locked (SQLITE_LOCKED). Wait a moment, then retry. If this keeps happening, look into the server log."
        }
        8 => {
            "The database of the Vanish server is read-only (SQLITE_READONLY). On the machine that runs the server, check that its data folder can be written to, then retry."
        }
        10 => {
            "The Vanish server could not read or write its database (SQLITE_IOERR). On the machine that runs the server, check the free space and the health of the disk, then retry. If it still fails, look into the server log."
        }
        11 => {
            "The database of the Vanish server appears damaged (SQLITE_CORRUPT). Keep the server's data folder and look into the server log before you restore a backup."
        }
        13 => {
            "The Vanish server could not save this change because its disk is full (SQLITE_FULL). Free space on the machine that runs the server, then retry."
        }
        14 => {
            "The Vanish server could not open a file of its database (SQLITE_CANTOPEN). On the machine that runs the server, check the free space and that its data and temporary folders exist and can be written to, then retry."
        }
        26 => {
            "The Vanish server could not read its database file (SQLITE_NOTADB). Keep the server's data folder and look into the server log before you restore a backup."
        }
        _ => {
            "The Vanish server could not complete this database request. Retry once; if it still fails, look into the server log."
        }
    }
}

pub(crate) fn readable(error: &Error) -> String {
    match error {
        Error::Database(
            vanish_db::Error::Sqlite(source) | vanish_db::Error::Open { source, .. },
        ) => {
            let code = match source {
                rusqlite::Error::SqliteFailure(failure, _) => failure.extended_code.get(),
                _ => 0,
            };
            advice(code).to_owned()
        }
        other => other.receipt_message(),
    }
}
