//! Tables as Markdown.

use crate::{MAX_COLUMNS, MAX_TEXT};

#[derive(Default)]
pub(crate) struct Table {
    rows: Vec<Vec<String>>,
    /// At least of the text it becomes.
    length: usize,
    /// Something was left out for its size.
    pub(crate) is_cut: bool,
}

fn cell(text: &str) -> String {
    text[..text.floor_char_boundary(MAX_TEXT)]
        .trim()
        .replace('|', "\\|")
        .replace('\n', "<br>")
}

impl Table {
    pub(crate) fn row(&mut self) {
        self.length += 2;
        if self.length > MAX_TEXT {
            self.is_cut = true;
        } else {
            self.rows.push(Vec::new());
        }
    }

    pub(crate) fn cell(&mut self, text: &str) {
        let Some(row) = self.rows.last_mut() else {
            return;
        };
        // One more than a sheet has, for the names of its rows.
        if self.length > MAX_TEXT || row.len() > MAX_COLUMNS {
            self.is_cut = true;
            return;
        }
        let cell = cell(text);
        self.length += cell.len() + 3;
        row.push(cell);
    }

    /// The first row is the header, as Markdown knows no table without one.
    pub(crate) fn markdown(&self) -> String {
        let width = self.rows.iter().map(Vec::len).max().unwrap_or(0);
        let width = width.min(MAX_COLUMNS + 1);
        let mut text = String::new();
        for (index, row) in self.rows.iter().enumerate() {
            // One wide row makes every other one as wide.
            if text.len() > MAX_TEXT {
                break;
            }
            text.push('|');
            for column in 0..width {
                text.push(' ');
                text.push_str(row.get(column).map_or("", String::as_str));
                text.push_str(" |");
            }
            text.push('\n');
            if index == 0 {
                text.push('|');
                text.push_str(&" --- |".repeat(width));
                text.push('\n');
            }
        }
        text
    }
}
