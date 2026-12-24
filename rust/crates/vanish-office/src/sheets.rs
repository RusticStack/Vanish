//! Excel: every sheet as a table with the names of its rows and columns.

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::ops::ControlFlow;

use quick_xml::events::BytesStart;

use crate::package::{Package, Token, attribute, of_kind, reference};
use crate::table::Table;
use crate::{Error, MAX_COLUMNS, MAX_TEXT, Text};

const MAX_ROWS: usize = 10_000;
const MAX_CELLS: usize = 200_000;
/// More do not fit into the text, even when they are empty.
const MAX_SHEETS: usize = 60_000;

/// `BC12` is column 54 (from 0).
fn column_of(cell: &str) -> Option<usize> {
    let letters = cell.bytes().take_while(u8::is_ascii_alphabetic);
    let number = letters.fold(0_usize, |number, letter| {
        number
            .saturating_mul(26)
            .saturating_add(usize::from(letter.to_ascii_uppercase() - b'A') + 1)
    });
    number.checked_sub(1)
}

fn column_name(mut column: usize) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + u8::try_from(column % 26).unwrap_or(0));
        match (column / 26).checked_sub(1) {
            Some(next) => column = next,
            None => break,
        }
    }
    name.iter().rev().copied().map(char::from).collect()
}

/// What the number in a cell means, where the number alone would mislead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meaning {
    Number,
    Percent,
    /// Days since 1900: a date, a time, or both.
    Date,
    /// Days that are shown as hours, like the sum of a time sheet.
    Duration,
}

fn meaning(code: &str) -> Meaning {
    let mut chars = code.chars();
    while let Some(char) = chars.next() {
        match char {
            '"' => drop(chars.by_ref().find(|char| *char == '"')),
            '\\' | '_' | '*' => drop(chars.next()),
            '[' => {
                let inside: String = chars.by_ref().take_while(|char| *char != ']').collect();
                let first = inside.chars().next().map(|char| char.to_ascii_lowercase());
                // [h] counts hours; [Red] and [$-407] are something else.
                if matches!(first, Some('h' | 'm' | 's'))
                    && inside.chars().all(|char| inside.starts_with(char))
                {
                    return Meaning::Duration;
                }
            }
            '%' => return Meaning::Percent,
            char if "ymdhs".contains(char.to_ascii_lowercase()) => return Meaning::Date,
            _ => {}
        }
    }
    Meaning::Number
}

/// Of the formats that every program knows by a number.
fn known_meaning(format: u32) -> Meaning {
    match format {
        9 | 10 => Meaning::Percent,
        46 => Meaning::Duration,
        14..=22 | 27..=36 | 45 | 47 | 50..=58 => Meaning::Date,
        _ => Meaning::Number,
    }
}

/// Days since 1970 to year, month, day (Howard Hinnant's `civil_from_days`).
fn civil(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day_of_year - (153 * shifted + 2) / 5 + 1)
}

/// A day number of Excel as a date, a time, or both.
#[expect(
    clippy::cast_possible_truncation,
    reason = "checked against Excel's last day"
)]
fn date(serial: f64, is_1904: bool) -> Option<String> {
    if !(0.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let seconds = (serial * 86_400.0).round() as i64;
    let (day, second) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let time = if second % 60 == 0 {
        format!("{:02}:{:02}", second / 3_600, second / 60 % 60)
    } else {
        format!(
            "{:02}:{:02}:{:02}",
            second / 3_600,
            second / 60 % 60,
            second % 60
        )
    };
    if day == 0 && !is_1904 {
        return Some(time);
    }
    let since_1970 = if is_1904 {
        day - 24_107
    } else {
        // Excel counts a 29 February 1900 that never was.
        day - if day < 60 { 25_568 } else { 25_569 }
    };
    let (year, month, day) = civil(since_1970);
    let date = format!("{year:04}-{month:02}-{day:02}");
    Some(if second == 0 {
        date
    } else {
        format!("{date} {time}")
    })
}

/// `36:00`, or with seconds where there are some.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "checked against Excel's last day"
)]
fn duration(days: f64) -> Option<String> {
    if days.abs() >= 2_958_466.0 || days.is_nan() {
        return None;
    }
    let seconds = (days.abs() * 86_400.0).round() as u64;
    let sign = if days < 0.0 && seconds > 0 { "-" } else { "" };
    let (hour, minute, second) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    Some(if second == 0 {
        format!("{sign}{hour}:{minute:02}")
    } else {
        format!("{sign}{hour}:{minute:02}:{second:02}")
    })
}

/// As Excel shows it: with 15 digits.
fn number(raw: &str) -> String {
    if raw.len() <= 16 || !raw.contains('.') {
        return raw.to_owned();
    }
    raw.parse::<f64>()
        .ok()
        .and_then(|value| format!("{value:.14e}").parse::<f64>().ok())
        .map_or_else(|| raw.to_owned(), |value| value.to_string())
}

/// The texts that cells share, in one piece: there can be millions.
#[derive(Default)]
struct Strings {
    all: String,
    ends: Vec<usize>,
}

impl Strings {
    fn get(&self, index: usize) -> Option<&str> {
        let end = *self.ends.get(index)?;
        let start = index.checked_sub(1).map_or(0, |before| self.ends[before]);
        self.all.get(start..end)
    }
}

struct Book {
    strings: Strings,
    /// By style.
    meanings: Vec<Meaning>,
    is_1904: bool,
}

impl Book {
    fn value(&self, kind: Option<&str>, style: Option<usize>, raw: String) -> String {
        match kind {
            Some("s") => {
                let index = raw.trim().parse::<usize>().ok();
                let text = index.and_then(|index| self.strings.get(index));
                text.unwrap_or_default().to_owned()
            }
            Some("b") => if raw.trim() == "1" { "TRUE" } else { "FALSE" }.to_owned(),
            Some("str" | "inlineStr" | "e" | "d") => raw,
            _ => {
                let raw = raw.trim();
                let meaning = style.and_then(|style| self.meanings.get(style));
                let shown = raw.parse::<f64>().ok().and_then(|value| match meaning {
                    Some(Meaning::Date) => date(value, self.is_1904),
                    Some(Meaning::Duration) => duration(value),
                    Some(Meaning::Percent) => {
                        Some(format!("{}%", number(&(value * 100.0).to_string())))
                    }
                    Some(Meaning::Number) | None => None,
                });
                shown.unwrap_or_else(|| number(raw))
            }
        }
    }
}

fn strings(package: &mut Package<impl Read + Seek>, part: Option<&str>) -> Result<Strings, Error> {
    let mut strings = Strings::default();
    let mut in_text = false;
    if let Some(part) = part {
        // How a Japanese word is spoken is no part of it.
        package.walk(part, &["rPh"], |token| {
            match token {
                Token::Close("si") => strings.ends.push(strings.all.len()),
                Token::Open("t", _) => in_text = true,
                Token::Close("t") => in_text = false,
                Token::Text(text) if in_text => strings.all.push_str(text),
                _ => {}
            }
            ControlFlow::Continue(())
        })?;
    }
    Ok(strings)
}

fn meanings(
    package: &mut Package<impl Read + Seek>,
    part: Option<&str>,
) -> Result<Vec<Meaning>, Error> {
    let mut own: HashMap<u32, Meaning> = HashMap::new();
    let mut meanings = Vec::new();
    let mut in_cells = false;
    if let Some(part) = part {
        package.walk(part, &[], |token| {
            match token {
                Token::Open("numFmt", element) => {
                    let id = attribute(element, "numFmtId").and_then(|id| id.parse().ok());
                    if let (Some(id), Some(code)) = (id, attribute(element, "formatCode")) {
                        own.insert(id, meaning(&code));
                    }
                }
                Token::Open("cellXfs", _) => in_cells = true,
                Token::Close("cellXfs") => in_cells = false,
                Token::Open("xf", element) if in_cells => {
                    let id = attribute(element, "numFmtId").and_then(|id| id.parse().ok());
                    let id: u32 = id.unwrap_or(0);
                    meanings.push(own.get(&id).copied().unwrap_or(known_meaning(id)));
                }
                _ => {}
            }
            ControlFlow::Continue(())
        })?;
    }
    Ok(meanings)
}

#[derive(Default)]
struct Cell {
    column: usize,
    kind: Option<String>,
    style: Option<usize>,
    raw: String,
    has_value: bool,
    has_formula: bool,
}

struct Row {
    number: usize,
    is_hidden: bool,
    cells: Vec<(usize, String)>,
}

#[derive(Default)]
struct Sheet {
    rows: Vec<Row>,
    hidden_columns: Vec<usize>,
    cells: usize,
    /// Of the texts of all cells: one shared text can be in each of them.
    length: usize,
    is_cut: bool,
    has_empty_formulas: bool,
}

fn is_yes(element: &BytesStart<'_>, name: &str) -> bool {
    matches!(attribute(element, name).as_deref(), Some("1" | "true"))
}

fn name(name: &str, is_hidden: bool) -> String {
    let hidden = if is_hidden { " (hidden)" } else { "" };
    format!("{name}{hidden}")
}

impl Sheet {
    fn table(&self) -> Table {
        let mut table = Table::default();
        let columns = self.rows.iter().flat_map(|row| &row.cells);
        let Some(last) = columns.map(|(column, _)| *column).max() else {
            return table;
        };
        table.row();
        table.cell("");
        for column in 0..=last {
            let is_hidden = self.hidden_columns.contains(&column);
            table.cell(&name(&column_name(column), is_hidden));
        }
        for row in &self.rows {
            table.row();
            table.cell(&name(&row.number.to_string(), row.is_hidden));
            let mut next = 0;
            for (column, text) in &row.cells {
                for _ in next..*column {
                    table.cell("");
                }
                table.cell(text);
                next = column + 1;
            }
        }
        table
    }
}

fn sheet(package: &mut Package<impl Read + Seek>, part: &str, book: &Book) -> Result<Sheet, Error> {
    let mut sheet = Sheet::default();
    let mut row = Row {
        number: 0,
        is_hidden: false,
        cells: Vec::new(),
    };
    let mut next_column = 0;
    let mut cell = Cell::default();
    let mut in_value = false;
    package.walk(part, &["rPh"], |token| {
        match token {
            Token::Open("col", element) if is_yes(element, "hidden") => {
                let number = |name| attribute(element, name).and_then(|n| n.parse::<usize>().ok());
                let first = number("min").unwrap_or(1).max(1);
                let last = number("max").unwrap_or(first).min(MAX_COLUMNS);
                if sheet.hidden_columns.len() < MAX_COLUMNS {
                    sheet.hidden_columns.extend(first - 1..last);
                }
            }
            Token::Open("row", element) => {
                let named = attribute(element, "r").and_then(|row| row.parse().ok());
                row.number = named.unwrap_or(row.number.saturating_add(1));
                row.is_hidden = is_yes(element, "hidden");
                next_column = 0;
            }
            Token::Open("c", element) => {
                let place = attribute(element, "r");
                cell = Cell {
                    column: place
                        .and_then(|cell| column_of(&cell))
                        .unwrap_or(next_column),
                    kind: attribute(element, "t"),
                    style: attribute(element, "s").and_then(|style| style.parse().ok()),
                    ..Cell::default()
                };
                next_column = cell.column.saturating_add(1);
            }
            Token::Open("f", _) => cell.has_formula = true,
            Token::Open("v" | "t", _) => {
                in_value = true;
                cell.has_value = true;
            }
            Token::Close("v" | "t") => in_value = false,
            Token::Text(text) if in_value => cell.raw.push_str(text),
            Token::Close("c") => {
                let cell = std::mem::take(&mut cell);
                sheet.has_empty_formulas |= cell.has_formula && !cell.has_value;
                let text = book.value(cell.kind.as_deref(), cell.style, cell.raw);
                if !cell.has_value || text.is_empty() {
                    return ControlFlow::Continue(());
                }
                if cell.column >= MAX_COLUMNS {
                    sheet.is_cut = true;
                    return ControlFlow::Continue(());
                }
                if sheet.rows.len() >= MAX_ROWS
                    || sheet.cells >= MAX_CELLS
                    || sheet.length > MAX_TEXT
                {
                    sheet.is_cut = true;
                    return ControlFlow::Break(());
                }
                sheet.cells += 1;
                sheet.length += text.len();
                row.cells.push((cell.column, text));
            }
            Token::Close("row") if !row.cells.is_empty() => {
                row.cells.sort_by_key(|(column, _)| *column);
                sheet.rows.push(Row {
                    cells: std::mem::take(&mut row.cells),
                    ..row
                });
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })?;
    if !row.cells.is_empty() {
        sheet.rows.push(row);
    }
    Ok(sheet)
}

pub(crate) fn read(package: &mut Package<impl Read + Seek>, out: &mut Text) -> Result<(), Error> {
    let workbook = package.main()?;
    let links = package.links(&workbook)?;
    let mut sheets: Vec<(String, &str)> = Vec::new();
    let mut is_1904 = false;
    package.walk(&workbook, &[], |token| {
        match token {
            Token::Open("workbookPr", element) => is_1904 = is_yes(element, "date1904"),
            Token::Open("sheet", element) => {
                let part = reference(element).and_then(|id| links.get(&id));
                if let Some(part) = part.filter(|link| link.kind == "worksheet")
                    && sheets.len() < MAX_SHEETS
                {
                    let is_hidden =
                        attribute(element, "state").is_some_and(|state| state != "visible");
                    let title = attribute(element, "name").unwrap_or_default();
                    let title = format!("## Sheet: {}", name(&title, is_hidden));
                    sheets.push((title, &part.target));
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })?;
    let book = Book {
        strings: strings(package, of_kind(&links, "sharedStrings"))?,
        meanings: meanings(package, of_kind(&links, "styles"))?,
        is_1904,
    };
    for (title, part) in sheets {
        if out.is_full() {
            out.is_cut = true;
            break;
        }
        let sheet = sheet(package, part, &book)?;
        let table = sheet.table();
        out.block(&title);
        if sheet.rows.is_empty() {
            out.block("(empty)");
        } else {
            out.block(&table.markdown());
        }
        out.has_empty_formulas |= sheet.has_empty_formulas;
        out.is_cut |= sheet.is_cut || table.is_cut;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_have_letters() {
        for (column, name) in [(0, "A"), (25, "Z"), (26, "AA"), (54, "BC"), (702, "AAA")] {
            assert_eq!(column_name(column), name);
            assert_eq!(column_of(&format!("{name}12")), Some(column));
        }
    }

    #[test]
    fn day_numbers_are_dates() {
        let on = |serial| date(serial, false).unwrap_or_default();
        assert_eq!(on(1.0), "1900-01-01");
        assert_eq!(on(61.0), "1900-03-01");
        assert_eq!(on(45_352.5), "2024-03-01 12:00");
        assert_eq!(on(0.75), "18:00");
        assert_eq!(date(0.0, true).as_deref(), Some("1904-01-01"));
        for (code, expected) in [
            ("dd.mm.yyyy", Meaning::Date),
            ("[h]:mm", Meaning::Duration),
            ("0.0%", Meaning::Percent),
            ("[Red]#,##0.00", Meaning::Number),
            ("0.0 \"days\"", Meaning::Number),
            ("General", Meaning::Number),
        ] {
            assert_eq!(meaning(code), expected, "{code}");
        }
        assert_eq!(duration(1.5).as_deref(), Some("36:00"));
        assert_eq!(duration(-0.0625).as_deref(), Some("-1:30"));
    }

    #[test]
    fn numbers_have_fifteen_digits() {
        assert_eq!(number("0.30000000000000004"), "0.3");
        assert_eq!(number("12.5"), "12.5");
    }
}
