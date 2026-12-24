//! Excel: every sheet as a table with the names of its rows and columns.

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::ops::ControlFlow;

use crate::package::{Package, Token, attribute, of_kind};
use crate::table::Table;
use crate::{Error, MAX_COLUMNS, MAX_TEXT, Text};

const MAX_ROWS: usize = 10_000;
const MAX_CELLS: usize = 200_000;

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

/// Whether a number format shows a date or a time.
fn is_date_format(code: &str) -> bool {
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
                    return true;
                }
            }
            char if "ymdhs".contains(char.to_ascii_lowercase()) => return true,
            _ => {}
        }
    }
    false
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

struct Book {
    strings: Vec<String>,
    /// By style: whether it shows dates.
    dates: Vec<bool>,
    is_1904: bool,
}

impl Book {
    fn value(&self, kind: Option<&str>, style: Option<usize>, raw: String) -> String {
        match kind {
            Some("s") => {
                let index = raw.trim().parse::<usize>().ok();
                let text = index.and_then(|index| self.strings.get(index));
                text.cloned().unwrap_or_default()
            }
            Some("b") => if raw.trim() == "1" { "TRUE" } else { "FALSE" }.to_owned(),
            Some("str" | "inlineStr" | "e" | "d") => raw,
            _ => {
                let raw = raw.trim();
                let is_date = style.is_some_and(|style| self.dates.get(style) == Some(&true));
                let serial = raw.parse::<f64>().ok().filter(|_| is_date);
                serial
                    .and_then(|serial| date(serial, self.is_1904))
                    .unwrap_or_else(|| number(raw))
            }
        }
    }
}

fn strings(
    package: &mut Package<impl Read + Seek>,
    part: Option<&str>,
) -> Result<Vec<String>, Error> {
    let mut strings: Vec<String> = Vec::new();
    let mut in_text = false;
    if let Some(part) = part {
        // How a Japanese word is spoken is no part of it.
        package.walk(part, &["rPh"], |token| {
            match token {
                Token::Open("si", _) => strings.push(String::new()),
                Token::Open("t", _) => in_text = true,
                Token::Close("t") => in_text = false,
                Token::Text(text) if in_text => {
                    if let Some(last) = strings.last_mut() {
                        last.push_str(text);
                    }
                }
                _ => {}
            }
            ControlFlow::Continue(())
        })?;
    }
    Ok(strings)
}

fn date_styles(
    package: &mut Package<impl Read + Seek>,
    part: Option<&str>,
) -> Result<Vec<bool>, Error> {
    let mut own: HashMap<u32, bool> = HashMap::new();
    let mut dates = Vec::new();
    let mut in_cells = false;
    if let Some(part) = part {
        package.walk(part, &[], |token| {
            match token {
                Token::Open("numFmt", element) => {
                    let id = attribute(element, "numFmtId").and_then(|id| id.parse().ok());
                    if let (Some(id), Some(code)) = (id, attribute(element, "formatCode")) {
                        own.insert(id, is_date_format(&code));
                    }
                }
                Token::Open("cellXfs", _) => in_cells = true,
                Token::Close("cellXfs") => in_cells = false,
                Token::Open("xf", element) if in_cells => {
                    let id = attribute(element, "numFmtId").and_then(|id| id.parse().ok());
                    let id: u32 = id.unwrap_or(0);
                    dates.push(own.get(&id).copied().unwrap_or(matches!(
                        id,
                        14..=22 | 27..=36 | 45..=47 | 50..=58
                    )));
                }
                _ => {}
            }
            ControlFlow::Continue(())
        })?;
    }
    Ok(dates)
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

#[derive(Default)]
struct Sheet {
    rows: Vec<(usize, Vec<(usize, String)>)>,
    cells: usize,
    /// Of the texts of all cells: one shared text can be in each of them.
    length: usize,
    is_cut: bool,
    has_empty_formulas: bool,
}

impl Sheet {
    fn markdown(&self) -> String {
        let columns = self.rows.iter().flat_map(|(_, cells)| cells);
        let Some(last) = columns.map(|(column, _)| *column).max() else {
            return "(empty)".to_owned();
        };
        let mut table = Table::default();
        table.row();
        table.cell("");
        for column in 0..=last {
            table.cell(&column_name(column));
        }
        // More would be cut anyway.
        let rows = MAX_TEXT / (last + 2) + 1;
        for (row, cells) in self.rows.iter().take(rows) {
            table.row();
            table.cell(&row.to_string());
            let mut next = 0;
            for (column, text) in cells {
                for _ in next..*column {
                    table.cell("");
                }
                table.cell(text);
                next = column + 1;
            }
        }
        table.markdown()
    }
}

fn sheet(package: &mut Package<impl Read + Seek>, part: &str, book: &Book) -> Result<Sheet, Error> {
    let mut sheet = Sheet::default();
    let mut row = 0;
    let mut next_column = 0;
    let mut cells = Vec::new();
    let mut cell = Cell::default();
    let mut in_value = false;
    package.walk(part, &["rPh"], |token| {
        match token {
            Token::Open("row", element) => {
                let named = attribute(element, "r").and_then(|row| row.parse().ok());
                row = named.unwrap_or(row + 1);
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
                next_column = cell.column + 1;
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
                if cell.column >= MAX_COLUMNS {
                    sheet.is_cut = true;
                } else if cell.has_value && !text.is_empty() {
                    sheet.cells += 1;
                    sheet.length += text.len();
                    cells.push((cell.column, text));
                }
                if sheet.length > MAX_TEXT || sheet.cells >= MAX_CELLS {
                    sheet.is_cut = true;
                    sheet.rows.push((row, std::mem::take(&mut cells)));
                    return ControlFlow::Break(());
                }
            }
            Token::Close("row") if !cells.is_empty() => {
                sheet.rows.push((row, std::mem::take(&mut cells)));
                if sheet.rows.len() >= MAX_ROWS {
                    sheet.is_cut = true;
                    return ControlFlow::Break(());
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })?;
    Ok(sheet)
}

pub(crate) fn read(package: &mut Package<impl Read + Seek>, out: &mut Text) -> Result<(), Error> {
    let workbook = package.main()?;
    let links = package.links(&workbook)?;
    let mut sheets = Vec::new();
    let mut is_1904 = false;
    package.walk(&workbook, &[], |token| {
        match token {
            Token::Open("workbookPr", element) => {
                let value = attribute(element, "date1904");
                is_1904 = matches!(value.as_deref(), Some("1" | "true"));
            }
            Token::Open("sheet", element) => {
                let part = attribute(element, "r:id").and_then(|id| links.get(&id));
                if let Some(part) = part.filter(|link| link.kind == "worksheet") {
                    let name = attribute(element, "name").unwrap_or_default();
                    let is_hidden =
                        attribute(element, "state").is_some_and(|state| state != "visible");
                    let hidden = if is_hidden { " (hidden)" } else { "" };
                    sheets.push((format!("## Sheet: {name}{hidden}"), part.target.clone()));
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })?;
    let book = Book {
        strings: strings(package, of_kind(&links, "sharedStrings"))?,
        dates: date_styles(package, of_kind(&links, "styles"))?,
        is_1904,
    };
    for (title, part) in sheets {
        let sheet = sheet(package, &part, &book)?;
        out.has_empty_formulas |= sheet.has_empty_formulas;
        if !(out.block(&title) && out.block(&sheet.markdown())) {
            break;
        }
        out.is_cut |= sheet.is_cut;
        if out.is_cut {
            break;
        }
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
        for (code, is_date) in [
            ("dd.mm.yyyy", true),
            ("[h]:mm", true),
            ("[Red]#,##0.00", false),
            ("0.0 \"days\"", false),
            ("General", false),
        ] {
            assert_eq!(is_date_format(code), is_date, "{code}");
        }
    }

    #[test]
    fn numbers_have_fifteen_digits() {
        assert_eq!(number("0.30000000000000004"), "0.3");
        assert_eq!(number("12.5"), "12.5");
    }
}
