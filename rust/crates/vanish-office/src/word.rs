//! Word: the text as it is with all changes accepted, then notes and comments.

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::ops::ControlFlow;

use quick_xml::events::BytesStart;

use crate::package::{Link, Package, Token, attribute, of_kind};
use crate::table::Table;
use crate::{Error, Text};

/// Deleted text, earlier formats, tab stops, and the second copy of a text box for old programs.
const SKIPPED: [&str; 6] = [
    "del",
    "moveFrom",
    "pPrChange",
    "rPrChange",
    "tabs",
    "Fallback",
];

/// A longer address is left out: it can be named by every link of the document.
const MAX_ADDRESS: usize = 2_000;
/// Of tables in tables.
const MAX_DEPTH: usize = 32;

#[derive(Default)]
struct Paragraph {
    text: String,
    heading: Option<usize>,
    list: Option<usize>,
    /// Where the text of an open link starts, and its address.
    links: Vec<(usize, Option<String>)>,
}

impl Paragraph {
    fn markdown(&self) -> String {
        let text = self.text.trim_end();
        if text.is_empty() {
            return String::new();
        }
        match (self.heading, self.list) {
            (Some(level), _) => format!("{} {}", "#".repeat(level.clamp(1, 6)), text.trim_start()),
            (None, Some(level)) => format!("{}- {text}", "  ".repeat(level.min(8))),
            (None, None) => text.to_owned(),
        }
    }
}

/// Text that is put somewhere else once it is complete: a table cell, a note.
#[derive(Default)]
struct Place {
    text: String,
    ends_in_list: bool,
}

impl Place {
    fn add(&mut self, block: &str, is_list: bool) {
        if block.is_empty() {
            return;
        }
        if !self.text.is_empty() {
            let is_same_list = is_list && self.ends_in_list;
            self.text.push_str(if is_same_list { "\n" } else { "\n\n" });
        }
        self.text.push_str(block);
        self.ends_in_list = is_list;
    }
}

struct Story<'a> {
    headings: &'a HashMap<String, usize>,
    links: &'a HashMap<String, Link>,
    out: &'a mut Text,
    /// Of the document itself: consecutive list items stay together in one block.
    list: String,
    paragraphs: Vec<Paragraph>,
    tables: Vec<Table>,
    places: Vec<Place>,
    /// The mark of the note that is read; `None` for a separator line.
    note: Option<String>,
    in_text: bool,
}

impl Story<'_> {
    fn say(&mut self, text: &str) {
        if let Some(paragraph) = self.paragraphs.last_mut() {
            paragraph.text.push_str(text);
        }
    }

    fn add(&mut self, block: &str, is_list: bool) {
        if let Some(place) = self.places.last_mut() {
            place.add(block, is_list);
        } else if is_list {
            if !self.list.is_empty() {
                self.list.push('\n');
            }
            self.list.push_str(block);
        } else if !block.is_empty() {
            self.end_list();
            self.out.block(block);
        }
    }

    fn end_list(&mut self) {
        let list = std::mem::take(&mut self.list);
        self.out.block(&list);
    }

    fn open(&mut self, name: &str, element: &BytesStart<'_>) {
        let value = || attribute(element, "val");
        let number = || value().and_then(|value| value.parse::<usize>().ok());
        match name {
            "p" => self.paragraphs.push(Paragraph::default()),
            "t" => self.in_text = true,
            "tab" => self.say("\t"),
            "br" | "cr" => self.say("\n"),
            "noBreakHyphen" => self.say("-"),
            "tbl" => self.tables.push(Table::default()),
            "tr" => {
                if let Some(table) = self.tables.last_mut() {
                    table.row();
                }
            }
            "tc" => self.places.push(Place::default()),
            "footnoteReference" | "endnoteReference" | "commentReference" => {
                if let Some(id) = attribute(element, "id") {
                    self.say(&mark(name, &id));
                }
            }
            "footnote" | "endnote" | "comment" => {
                self.places.push(Place::default());
                let is_text = attribute(element, "type").is_none_or(|kind| kind == "normal");
                self.note = attribute(element, "id").filter(|_| is_text).map(|id| {
                    let author = attribute(element, "author");
                    let author = author.map_or_else(String::new, |author| format!(" {author}"));
                    format!("{}{author}:", mark(name, &id))
                });
            }
            _ => {
                let Some(paragraph) = self.paragraphs.last_mut() else {
                    return;
                };
                match name {
                    "pStyle" => {
                        let heading = value().and_then(|style| self.headings.get(&style).copied());
                        paragraph.heading = heading.or(paragraph.heading);
                    }
                    "outlineLvl" => {
                        let level = number().filter(|level| *level < 9).map(|level| level + 1);
                        paragraph.heading = level.or(paragraph.heading);
                    }
                    "ilvl" => paragraph.list = number(),
                    "numId" => {
                        paragraph.list = number()
                            .filter(|list| *list > 0)
                            .map(|_| paragraph.list.unwrap_or(0));
                    }
                    "hyperlink" => {
                        let link = attribute(element, "r:id").and_then(|id| self.links.get(&id));
                        let address = link
                            .filter(|link| link.is_external && link.target.len() <= MAX_ADDRESS);
                        paragraph.links.push((
                            paragraph.text.len(),
                            address.map(|link| link.target.clone()),
                        ));
                    }
                    _ => {}
                }
            }
        }
    }

    fn close(&mut self, name: &str) {
        match name {
            "t" => self.in_text = false,
            "p" => {
                if let Some(paragraph) = self.paragraphs.pop() {
                    let is_list = paragraph.list.is_some() && paragraph.heading.is_none();
                    let block = paragraph.markdown();
                    self.add(&block, is_list && !block.is_empty());
                }
            }
            "hyperlink" => {
                if let Some(paragraph) = self.paragraphs.last_mut()
                    && let Some((start, Some(address))) = paragraph.links.pop()
                {
                    let text = paragraph.text.split_off(start);
                    paragraph
                        .text
                        .push_str(&if text == address || text.trim().is_empty() {
                            address
                        } else {
                            format!("[{text}]({address})")
                        });
                }
            }
            "tc" => {
                if let (Some(cell), Some(table)) = (self.places.pop(), self.tables.last_mut()) {
                    table.cell(&cell.text);
                }
            }
            "tbl" => {
                if let Some(table) = self.tables.pop() {
                    self.add(table.markdown().trim_end(), false);
                }
            }
            "footnote" | "endnote" | "comment" => {
                if let (Some(note), Some(mark)) = (self.places.pop(), self.note.take())
                    && !note.text.trim().is_empty()
                {
                    self.out
                        .block(&format!("{mark} {}", note.text.trim_start()));
                }
            }
            _ => {}
        }
    }

    fn token(&mut self, token: Token<'_>) -> ControlFlow<()> {
        match token {
            Token::Open(name, element) => self.open(name, element),
            Token::Close(name) => self.close(name),
            Token::Text(text) if self.in_text => self.say(text),
            Token::Text(_) => {}
        }
        self.out.is_cut |= self.tables.len() > MAX_DEPTH;
        if self.out.is_cut || self.list.len() > crate::MAX_TEXT {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }
}

fn mark(name: &str, id: &str) -> String {
    match name {
        "footnoteReference" | "footnote" => format!("[^{id}]"),
        "endnoteReference" | "endnote" => format!("[^end{id}]"),
        _ => format!("[comment {id}]"),
    }
}

/// The headings among the styles: their names are the same in every language, their ids are not.
fn headings(
    package: &mut Package<impl Read + Seek>,
    styles: Option<&str>,
) -> Result<HashMap<String, usize>, Error> {
    let mut headings = HashMap::new();
    let mut style = String::new();
    let Some(styles) = styles else {
        return Ok(headings);
    };
    package.walk(styles, &[], |token| {
        if let Token::Open(name, element) = token {
            match name {
                "style" => style = attribute(element, "styleId").unwrap_or_default(),
                "name" => {
                    let name = attribute(element, "val").unwrap_or_default();
                    let name = name.to_ascii_lowercase();
                    let level = if name == "title" {
                        Some(1)
                    } else {
                        name.strip_prefix("heading ")
                            .and_then(|level| level.parse().ok())
                    };
                    if let Some(level) = level {
                        headings.insert(style.clone(), level);
                    }
                }
                "outlineLvl" => {
                    let level = attribute(element, "val").and_then(|level| level.parse().ok());
                    if let Some(level) = level.filter(|level: &usize| *level < 9) {
                        headings.entry(style.clone()).or_insert(level + 1);
                    }
                }
                _ => {}
            }
        }
        ControlFlow::Continue(())
    })?;
    Ok(headings)
}

pub(crate) fn read(package: &mut Package<impl Read + Seek>, out: &mut Text) -> Result<(), Error> {
    let document = package.main()?;
    let links = package.links(&document)?;
    let headings = headings(package, of_kind(&links, "styles"))?;
    let mut parts = vec![document];
    for kind in ["footnotes", "endnotes", "comments"] {
        parts.extend(of_kind(&links, kind).map(str::to_owned));
    }
    for (index, part) in parts.iter().enumerate() {
        let mut story = Story {
            headings: &headings,
            links: &links,
            out: &mut *out,
            list: String::new(),
            paragraphs: Vec::new(),
            tables: Vec::new(),
            places: Vec::new(),
            note: None,
            in_text: false,
        };
        let found = package.walk(part, &SKIPPED, |token| story.token(token))?;
        story.end_list();
        if index == 0 && !found {
            return Err(Error::Missing("the text"));
        }
    }
    Ok(())
}
