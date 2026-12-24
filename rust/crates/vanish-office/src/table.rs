//! Tables as Markdown.

#[derive(Default)]
pub(crate) struct Table {
    rows: Vec<Vec<String>>,
}

fn cell(text: &str) -> String {
    text.trim().replace('|', "\\|").replace('\n', "<br>")
}

impl Table {
    pub(crate) fn row(&mut self) {
        self.rows.push(Vec::new());
    }

    pub(crate) fn cell(&mut self, text: &str) {
        if let Some(row) = self.rows.last_mut() {
            row.push(cell(text));
        }
    }

    /// The first row is the header, as Markdown knows no table without one.
    pub(crate) fn markdown(&self) -> String {
        let width = self.rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut text = String::new();
        for (index, row) in self.rows.iter().enumerate() {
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
