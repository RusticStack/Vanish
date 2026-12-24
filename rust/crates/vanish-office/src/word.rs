//! Word: the text as it is with all changes accepted, then notes and comments.

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::ops::ControlFlow;

use quick_xml::events::BytesStart;

use crate::package::{Link, Package, Token, attribute, of_kind, reference};
use crate::table::Table;
use crate::{Error, MAX_COLUMNS, MAX_TEXT, Text};

/// Deleted text, earlier formats, tab stops, how a word is spoken, and the second copy of a text
/// box for old programs.
const SKIPPED: [&str; 7] = [
    "del",
    "moveFrom",
    "pPrChange",
    "rPrChange",
    "tabs",
    "rt",
    "Fallback",
];
const MAX_STYLES: usize = 10_000;
/// Of styles that are based on each other, which can go in a circle.
const MAX_BASES: usize = 16;

#[derive(Default)]
struct Paragraph {
    text: String,
    heading: Option<usize>,
    list: Option<usize>,
    /// Where the text of an open link starts, and its address.
    links: Vec<(usize, Option<String>)>,
    /// Whether the open run is struck out, and whether the text so far ends that way.
    is_struck: bool,
    ends_struck: bool,
}

impl Paragraph {
    /// Past the limit nothing is added: what is there is cut anyway.
    fn say(&mut self, text: &str) {
        if text.is_empty() || self.text.len() > MAX_TEXT {
            return;
        }
        if self.is_struck != self.ends_struck {
            self.text.push_str("~~");
            self.ends_struck = self.is_struck;
        }
        self.text.push_str(text);
    }

    fn end_struck(&mut self) {
        if std::mem::take(&mut self.ends_struck) {
            self.text.push_str("~~");
        }
    }

    fn end_link(&mut self) {
        self.end_struck();
        if let Some((start, Some(address))) = self.links.pop()
            && self.text.len() <= MAX_TEXT
        {
            let text = self.text.split_off(start);
            self.text
                .push_str(&if text == address || text.trim().is_empty() {
                    address
                } else {
                    format!("[{text}]({address})")
                });
        }
    }

    fn markdown(&mut self) -> String {
        self.end_struck();
        let text = self.text.trim_end();
        if text.is_empty() {
            return String::new();
        }
        match (self.heading, self.list) {
            (Some(level), _) => {
                let text = text.trim_start().replace('\n', " ");
                format!("{} {text}", "#".repeat(level.clamp(1, 6)))
            }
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
    /// How many columns of its table a cell takes.
    span: usize,
}

impl Place {
    fn add(&mut self, block: &str, is_list: bool) {
        if block.is_empty() || self.text.len() > MAX_TEXT {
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
    styles: &'a Styles,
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
            paragraph.say(text);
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
            "gridSpan" => {
                if let Some(cell) = self.places.last_mut() {
                    cell.span = number().unwrap_or(1).min(MAX_COLUMNS);
                }
            }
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
                        let style = value().unwrap_or_default();
                        paragraph.heading = self.styles.find(&style, |style| style.heading);
                        paragraph.list = self.styles.find(&style, |style| style.list).flatten();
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
                        let link = reference(element).and_then(|id| self.links.get(&id));
                        let address = link.filter(|link| link.is_external);
                        paragraph.end_struck();
                        paragraph.links.push((
                            paragraph.text.len(),
                            address.map(|link| link.target.clone()),
                        ));
                    }
                    "r" => paragraph.is_struck = false,
                    "strike" | "dstrike" => {
                        let value = value();
                        paragraph.is_struck =
                            !matches!(value.as_deref(), Some("0" | "false" | "off"));
                    }
                    "docPr" => {
                        if let Some(image) = image(element) {
                            paragraph.say(&image);
                        }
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
                if let Some(mut paragraph) = self.paragraphs.pop() {
                    let is_list = paragraph.list.is_some() && paragraph.heading.is_none();
                    let block = paragraph.markdown();
                    self.add(&block, is_list && !block.is_empty());
                }
            }
            "hyperlink" => {
                if let Some(paragraph) = self.paragraphs.last_mut() {
                    paragraph.end_link();
                }
            }
            "tc" => {
                if let (Some(cell), Some(table)) = (self.places.pop(), self.tables.last_mut()) {
                    table.cell(&cell.text);
                    for _ in 1..cell.span {
                        table.cell("");
                    }
                }
            }
            "tbl" => {
                // What no longer fits is not worth the time.
                let place = self.places.last();
                let has_room = place.is_none_or(|place| place.text.len() <= MAX_TEXT);
                if let Some(table) = self.tables.pop()
                    && has_room
                {
                    self.out.is_cut |= table.is_cut;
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
        if self.out.is_full() || self.list.len() > MAX_TEXT {
            self.out.is_cut = true;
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

/// `![what it shows]()`, for a picture whose author says it.
pub(crate) fn image(element: &BytesStart<'_>) -> Option<String> {
    let text = attribute(element, "descr")?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| format!("![{text}]()"))
}

#[derive(Default)]
struct Style {
    based_on: Option<String>,
    heading: Option<usize>,
    /// The level in a list, or that it is in none.
    list: Option<Option<usize>>,
}

struct Styles(HashMap<String, Style>);

impl Styles {
    fn read(package: &mut Package<impl Read + Seek>, part: Option<&str>) -> Result<Self, Error> {
        let mut styles = HashMap::new();
        let Some(part) = part else {
            return Ok(Self(styles));
        };
        let mut id = String::new();
        let mut style = Style::default();
        package.walk(part, &["pPrChange"], |token| {
            let (name, element) = match token {
                Token::Open(name, element) => (name, element),
                Token::Close("style") => {
                    let (id, style) = (std::mem::take(&mut id), std::mem::take(&mut style));
                    if styles.len() < MAX_STYLES {
                        styles.insert(id, style);
                    }
                    return ControlFlow::Continue(());
                }
                _ => return ControlFlow::Continue(()),
            };
            let value = || attribute(element, "val");
            let number = || value().and_then(|value| value.parse::<usize>().ok());
            match name {
                "style" => id = attribute(element, "styleId").unwrap_or_default(),
                // The names are the same in every language, the ids are not.
                "name" => {
                    let name = value().unwrap_or_default().to_ascii_lowercase();
                    style.heading = if name == "title" {
                        Some(1)
                    } else {
                        name.strip_prefix("heading ")
                            .and_then(|level| level.parse().ok())
                    };
                }
                "basedOn" => style.based_on = value(),
                "outlineLvl" => {
                    let level = number().filter(|level| *level < 9).map(|level| level + 1);
                    style.heading = style.heading.or(level);
                }
                "ilvl" => style.list = Some(number()),
                "numId" => {
                    let level = style.list.flatten().unwrap_or(0);
                    style.list = Some((number() != Some(0)).then_some(level));
                }
                _ => {}
            }
            ControlFlow::Continue(())
        })?;
        Ok(Self(styles))
    }

    /// What a style says, or else one it is based on.
    fn find<T>(&self, id: &str, wanted: impl Fn(&Style) -> Option<T>) -> Option<T> {
        let mut style = self.0.get(id)?;
        for _ in 0..MAX_BASES {
            let found = wanted(style);
            if found.is_some() {
                return found;
            }
            style = self.0.get(style.based_on.as_deref()?)?;
        }
        None
    }
}

pub(crate) fn read(package: &mut Package<impl Read + Seek>, out: &mut Text) -> Result<(), Error> {
    let document = package.main()?;
    let links = package.links(&document)?;
    let styles = Styles::read(package, of_kind(&links, "styles"))?;
    let mut parts = vec![document];
    for kind in ["footnotes", "endnotes", "comments"] {
        parts.extend(of_kind(&links, kind).map(str::to_owned));
    }
    for (index, part) in parts.iter().enumerate() {
        // The notes have links of their own, under the same ids.
        let links = package.links(part)?;
        let mut story = Story {
            styles: &styles,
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
