//! What is in an SQLite file: its tables and their rows, only to read.

use std::io::Cursor;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, MAIN_DB};

/// The largest file that is opened; it is held in memory.
pub const MOST_FILE: u64 = 50 * 1024 * 1024;
/// Rows of one page.
pub const PAGE: u32 = 50;
const MOST_TABLES: usize = 100;
const MOST_COLUMNS: usize = 50;
const MOST_LETTERS: usize = 1024;

const DAMAGED: &str = "This is not a readable SQLite database.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableInfo {
    pub name: String,
    pub rows: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    Null,
    Text(String),
    /// So many bytes, which are not shown.
    Blob(u64),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

pub struct Database {
    connection: Connection,
    tables: Vec<TableInfo>,
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn said(error: &rusqlite::Error) -> String {
    match error {
        rusqlite::Error::SqliteFailure(_, Some(text)) => text.clone(),
        other => other.to_string(),
    }
}

impl Database {
    /// Opens a copy in memory. The error is the text for the user.
    pub fn open(mut bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.len() as u64 > MOST_FILE {
            return Err("Preview limited to files under 50 MB.".to_owned());
        }
        if !bytes.starts_with(b"SQLite format 3\0") {
            return Err(DAMAGED.to_owned());
        }
        // With a write-ahead log SQLite wants a second file, which memory has not. What the log
        // still holds is not in this file either way.
        for mark in bytes.iter_mut().skip(18).take(2) {
            *mark = 1;
        }
        let read = |connection: &mut Connection| {
            let size = bytes.len();
            connection.deserialize_read_exact(MAIN_DB, Cursor::new(&bytes), size, true)?;
            connection.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
            let mut names = connection.prepare(
                "SELECT name FROM sqlite_schema WHERE type='table' AND substr(name, 1, 7) != 'sqlite_' \
                 AND sql NOT LIKE 'CREATE VIRTUAL TABLE%' ORDER BY name",
            )?;
            let names = names.query_map([], |row| row.get(0))?;
            names.collect::<Result<Vec<String>, _>>()
        };
        let mut connection = Connection::open_in_memory().map_err(|error| said(&error))?;
        let names = read(&mut connection).map_err(|error| said(&error))?;
        drop(bytes);
        if names.len() > MOST_TABLES {
            return Err("Database previews are limited to 100 tables.".to_owned());
        }
        let mut tables = Vec::with_capacity(names.len());
        for name in names {
            let rows = count(&connection, &name).map_err(|error| said(&error))?;
            tables.push(TableInfo { name, rows });
        }
        Ok(Self { connection, tables })
    }

    #[must_use]
    pub fn tables(&self) -> &[TableInfo] {
        &self.tables
    }

    /// One page of a table, counted from 0.
    pub fn page(&self, table: &str, page: u32) -> Result<Page, String> {
        if !self.tables.iter().any(|known| known.name == table) {
            return Err("This table is unavailable.".to_owned());
        }
        self.read(table, page).map_err(|error| said(&error))
    }

    fn read(&self, table: &str, page: u32) -> rusqlite::Result<Page> {
        // Hidden columns of a table say 1.
        let mut named = self.connection.prepare(
            "SELECT name FROM pragma_table_xinfo(?1) WHERE hidden != 1 ORDER BY cid LIMIT ?2",
        )?;
        let columns = named
            .query_map((table, MOST_COLUMNS), |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        // Long texts are cut before they are copied.
        let fields: Vec<String> = columns
            .iter()
            .map(|column| {
                let field = quoted(column);
                format!(
                    "CASE WHEN typeof({field}) = 'blob' THEN length({field}) \
                     ELSE substr(CAST({field} AS TEXT), 1, {MOST_LETTERS}) END"
                )
            })
            .collect();
        let mut asked = self.connection.prepare(&format!(
            "SELECT {} FROM {} LIMIT {PAGE} OFFSET {}",
            fields.join(","),
            quoted(table),
            u64::from(page) * u64::from(PAGE),
        ))?;
        let mut found = asked.query([])?;
        let mut rows = Vec::new();
        while let Some(row) = found.next()? {
            let cells = (0..columns.len()).map(|at| {
                Ok(match row.get_ref(at)? {
                    ValueRef::Null => Cell::Null,
                    ValueRef::Integer(size) => Cell::Blob(size.unsigned_abs()),
                    ValueRef::Text(text) => Cell::Text(String::from_utf8_lossy(text).into_owned()),
                    ValueRef::Real(_) | ValueRef::Blob(_) => Cell::Null,
                })
            });
            rows.push(cells.collect::<rusqlite::Result<_>>()?);
        }
        Ok(Page { columns, rows })
    }
}

fn count(connection: &Connection, table: &str) -> rusqlite::Result<u64> {
    let ask = |hint: &str| {
        let sql = format!("SELECT count(*) FROM {}{hint}", quoted(table));
        connection.query_row(&sql, [], |row| row.get::<_, i64>(0))
    };
    // An index sorted by rules only its own program knows cannot be counted.
    let rows = ask("").or_else(|_| ask(" NOT INDEXED"))?;
    Ok(rows.unsigned_abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(sql: &str) -> Vec<u8> {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(sql).unwrap();
        connection.serialize(MAIN_DB).unwrap().to_vec()
    }

    #[test]
    fn tables_are_read_page_by_page() {
        let database = Database::open(file(
            "CREATE TABLE \"od\"\"d\" (id INTEGER, note TEXT, data BLOB, price REAL);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60)
             INSERT INTO \"od\"\"d\" SELECT i, printf('%.*c', 2000, 'x'), x'0102', i / 2.0 FROM n;
             INSERT INTO \"od\"\"d\" (id) VALUES (61);
             CREATE TABLE empty (a);",
        ))
        .unwrap();
        let tables: Vec<_> = database
            .tables()
            .iter()
            .map(|table| (table.name.as_str(), table.rows))
            .collect();
        assert_eq!(tables, [("empty", 0), ("od\"d", 61)]);
        let first = database.page("od\"d", 0).unwrap();
        assert_eq!(first.columns, ["id", "note", "data", "price"]);
        assert_eq!(first.rows.len(), 50);
        assert_eq!(first.rows[0][0], Cell::Text("1".to_owned()));
        assert_eq!(first.rows[0][1], Cell::Text("x".repeat(1024)));
        assert_eq!(first.rows[0][2], Cell::Blob(2));
        assert_eq!(first.rows[0][3], Cell::Text("0.5".to_owned()));
        let second = database.page("od\"d", 1).unwrap();
        assert_eq!(second.rows.len(), 11);
        assert_eq!(second.rows[10][1], Cell::Null);
        assert!(database.page("sqlite_schema", 0).is_err());
    }

    #[test]
    fn a_database_with_a_write_ahead_log_opens() {
        let mut bytes = file("CREATE TABLE a (b); INSERT INTO a VALUES (1);");
        bytes[18..20].fill(2);
        assert_eq!(Database::open(bytes).unwrap().tables()[0].rows, 1);
        assert!(Database::open(b"no database".to_vec()).is_err());
    }
}
