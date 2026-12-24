//! PowerPoint: one section for each slide, with the speaker's notes.

use std::io::{Read, Seek};
use std::ops::ControlFlow;

use quick_xml::events::BytesStart;

use crate::package::{Package, Token, attribute, of_kind};
use crate::table::Table;
use crate::{Error, Text};

/// What a shape is for, as far as it changes how it is read.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Role {
    #[default]
    Text,
    Title,
    /// The text of the notes.
    Body,
    /// Date, footer, slide number.
    Frame,
}

#[derive(Default)]
struct Slide {
    title: String,
    blocks: Vec<String>,
    notes: Vec<String>,
    is_hidden: bool,
    role: Role,
    /// Of the shape that is read.
    lines: Vec<String>,
    line: String,
    table: Option<Table>,
    in_text: bool,
}

impl Slide {
    fn open(&mut self, name: &str, element: &BytesStart<'_>) {
        match name {
            "sld" => {
                let show = attribute(element, "show");
                self.is_hidden = matches!(show.as_deref(), Some("0" | "false"));
            }
            "sp" => self.role = Role::Text,
            "ph" => {
                self.role = match attribute(element, "type").as_deref() {
                    Some("title" | "ctrTitle") => Role::Title,
                    Some("body") => Role::Body,
                    Some("dt" | "ftr" | "hdr" | "sldNum") => Role::Frame,
                    _ => Role::Text,
                };
            }
            "p" => self.line.clear(),
            "pPr" => {
                let level = attribute(element, "lvl").and_then(|level| level.parse().ok());
                let level: usize = level.unwrap_or(0);
                if level > 0 {
                    self.line = format!("{}- ", "  ".repeat(level.min(8) - 1));
                }
            }
            "t" => self.in_text = true,
            "br" => self.line.push('\n'),
            "tbl" => self.table = Some(Table::default()),
            "tr" => {
                if let Some(table) = &mut self.table {
                    table.row();
                }
            }
            _ => {}
        }
    }

    fn close(&mut self, name: &str, is_notes: bool) {
        match name {
            "t" => self.in_text = false,
            "p" => {
                let line = std::mem::take(&mut self.line);
                if !line.trim_matches([' ', '-', '\n']).is_empty() {
                    self.lines.push(line);
                }
            }
            "tc" => {
                let text = std::mem::take(&mut self.lines).join("\n");
                if let Some(table) = &mut self.table {
                    table.cell(&text);
                }
            }
            "tbl" => {
                if let Some(table) = self.table.take() {
                    self.blocks.push(table.markdown());
                }
            }
            "sp" => {
                let text = std::mem::take(&mut self.lines).join("\n");
                match self.role {
                    _ if text.is_empty() => {}
                    Role::Body if is_notes => self.notes.push(text),
                    _ if is_notes => {}
                    Role::Frame => {}
                    Role::Title => self.title = text.replace('\n', " "),
                    Role::Text | Role::Body => self.blocks.push(text),
                }
            }
            _ => {}
        }
    }

    fn read(
        &mut self,
        package: &mut Package<impl Read + Seek>,
        part: &str,
        is_notes: bool,
    ) -> Result<(), Error> {
        package.walk(part, &["Fallback"], |token| {
            match token {
                Token::Open(name, element) => self.open(name, element),
                Token::Close(name) => self.close(name, is_notes),
                Token::Text(text) if self.in_text => self.line.push_str(text),
                Token::Text(_) => {}
            }
            ControlFlow::Continue(())
        })?;
        Ok(())
    }
}

pub(crate) fn read(package: &mut Package<impl Read + Seek>, out: &mut Text) -> Result<(), Error> {
    let presentation = package.main()?;
    let links = package.links(&presentation)?;
    let mut slides = Vec::new();
    package.walk(&presentation, &[], |token| {
        if let Token::Open("sldId", element) = token {
            let id = attribute(element, "r:id");
            slides.extend(id.and_then(|id| Some(links.get(&id)?.target.clone())));
        }
        ControlFlow::Continue(())
    })?;
    for (index, part) in slides.iter().enumerate() {
        let mut slide = Slide::default();
        slide.read(package, part, false)?;
        if let Some(notes) = of_kind(&package.links(part)?, "notesSlide") {
            slide.read(package, notes, true)?;
        }
        let hidden = if slide.is_hidden { " (hidden)" } else { "" };
        let colon = if slide.title.is_empty() { "" } else { ": " };
        let title = format!("## Slide {}{hidden}{colon}{}", index + 1, slide.title);
        let mut blocks = vec![title];
        blocks.append(&mut slide.blocks);
        if !slide.notes.is_empty() {
            blocks.push(format!("Notes: {}", slide.notes.join("\n")));
        }
        if !blocks.iter().all(|block| out.block(block)) {
            break;
        }
    }
    Ok(())
}
