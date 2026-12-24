//! A CSV or TSV file as rows. Only where the rows start is kept; cells are read as they are shown.

use std::ops::Range;

/// More columns than this are not shown.
pub const COLUMNS: usize = 1024;
/// More rows than this are not shown.
pub const ROWS: usize = 5_000_000;
/// Rows that decide how many columns there are.
const LOOKED_AT: usize = 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    separator: u8,
    /// A quote mark at the start of a cell is a letter: one of them is never closed.
    literal: bool,
    rows: Vec<Range<usize>>,
    columns: Vec<String>,
    cut: bool,
}

impl Table {
    /// Finds the rows of `text`. The first one names the columns.
    #[must_use]
    pub fn read(text: &str, tabs: bool) -> Self {
        let separator = if tabs { b'\t' } else { separator(text) };
        let (rows, literal) = match records(text, separator, false) {
            Some(rows) => (rows, false),
            None => (records(text, separator, true).unwrap_or_default(), true),
        };
        let mut table = Self {
            separator,
            literal,
            cut: rows.len() > ROWS,
            rows,
            columns: Vec::new(),
        };
        table.rows.truncate(ROWS + 1);
        let looked_at = 0..table.rows.len().min(LOOKED_AT);
        let widest = looked_at.map(|row| table.record(text, row).len()).max();
        let widest = widest.unwrap_or_default();
        table.cut |= widest > COLUMNS;
        let mut columns = table.record(text, 0);
        columns.resize(widest.min(COLUMNS), String::new());
        for (index, name) in columns.iter_mut().enumerate() {
            if name.trim().is_empty() {
                *name = letters(index);
            }
        }
        table.columns = columns;
        table
    }

    #[must_use]
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    /// The rows below the names.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len().saturating_sub(1)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Not every row or column is shown.
    #[must_use]
    pub fn cut(&self) -> bool {
        self.cut
    }

    /// The cells of a row below the names, from 0. `text` is the one the table was read from.
    #[must_use]
    pub fn cells(&self, text: &str, row: usize) -> Vec<String> {
        let mut cells = self.record(text, row + 1);
        cells.truncate(COLUMNS);
        cells
    }

    fn record(&self, text: &str, row: usize) -> Vec<String> {
        let Some(record) = self.rows.get(row).and_then(|at| text.get(at.clone())) else {
            return Vec::new();
        };
        let mut cells = Vec::new();
        let mut rest = record;
        loop {
            let (cell, next) = self.cell(rest);
            cells.push(cell);
            match next {
                Some(next) if cells.len() <= COLUMNS => rest = next,
                _ => return cells,
            }
        }
    }

    /// The first cell of `rest`, and what follows its separator.
    fn cell<'a>(&self, rest: &'a str) -> (String, Option<&'a str>) {
        let separator = char::from(self.separator);
        let plain = |rest: &'a str| match rest.split_once(separator) {
            Some((cell, next)) => (cell, Some(next)),
            None => (rest, None),
        };
        if self.literal || !rest.starts_with('"') {
            let (cell, next) = plain(rest);
            return (cell.to_owned(), next);
        }
        let mut cell = String::new();
        let mut inner = &rest[1..];
        while let Some((part, after)) = inner.split_once('"') {
            cell.push_str(part);
            if let Some(more) = after.strip_prefix('"') {
                cell.push('"');
                inner = more;
                continue;
            }
            let (left, next) = plain(after);
            cell.push_str(left);
            return (cell, next);
        }
        cell.push_str(inner);
        (cell, None)
    }
}

/// Where the rows are, empty lines left out. `None` when a quote mark is never closed.
fn records(text: &str, separator: u8, literal: bool) -> Option<Vec<Range<usize>>> {
    let bytes = text.as_bytes();
    let mut rows = Vec::new();
    let (mut start, mut at) = (0, 0);
    let mut cell_starts = true;
    let mut push = |start: usize, end: usize| {
        let end = if end > start && bytes[end - 1] == b'\r' {
            end - 1
        } else {
            end
        };
        if end > start {
            rows.push(start..end);
        }
        rows.len() > ROWS + 1
    };
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == b'"' && cell_starts && !literal {
            // To the mark that ends the cell; two in a row are one that belongs to it.
            loop {
                at += 1 + bytes[at + 1..].iter().position(|byte| *byte == b'"')?;
                if bytes.get(at + 1) != Some(&b'"') {
                    break;
                }
                at += 1;
            }
        } else if byte == b'\n' {
            if push(start, at) {
                return Some(rows);
            }
            start = at + 1;
        }
        cell_starts = byte == separator || byte == b'\n';
        at += 1;
    }
    push(start, bytes.len());
    Some(rows)
}

/// `;` when the first line has more of them than commas.
fn separator(text: &str) -> u8 {
    let mut quoted = false;
    let (mut commas, mut semicolons) = (0, 0);
    for byte in text.bytes() {
        match byte {
            b'"' => quoted = !quoted,
            b'\n' if !quoted => break,
            b',' if !quoted => commas += 1,
            b';' if !quoted => semicolons += 1,
            _ => {}
        }
    }
    if semicolons > commas { b';' } else { b',' }
}

/// The name of a column without one: A to Z, AA, AB and on.
fn letters(index: usize) -> String {
    let mut name = Vec::new();
    let mut left = index + 1;
    while left > 0 {
        left -= 1;
        name.push(char::from(
            b'A' + u8::try_from(left % 26).unwrap_or_default(),
        ));
        left /= 26;
    }
    name.iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_cells_keep_separators_and_line_breaks() {
        let text = "name,note,\r\nA,\"x, \"\"y\"\"\nz\",3\r\n\r\nB,\n";
        let table = Table::read(text, false);
        assert_eq!(table.columns(), ["name", "note", "C"]);
        assert_eq!((table.len(), table.cut()), (2, false));
        assert_eq!(table.cells(text, 0), ["A", "x, \"y\"\nz", "3"]);
        assert_eq!(table.cells(text, 1), ["B", ""]);
        assert_eq!(table.cells(text, 2), Vec::<String>::new());
    }

    #[test]
    fn an_open_quote_does_not_swallow_the_file() {
        let text = "a;b\n\"5 in;1\n6;2\n";
        let table = Table::read(text, false);
        assert_eq!(table.len(), 2);
        assert_eq!(table.cells(text, 0), ["\"5 in", "1"]);
        assert_eq!(Table::read("", false).columns(), Vec::<String>::new());
        assert_eq!(
            (letters(25), letters(26), letters(702)),
            ("Z".into(), "AA".into(), "AAA".into())
        );
    }
}
