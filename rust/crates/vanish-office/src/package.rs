//! The archive of an Office document: its XML parts and how they point at each other.

use std::collections::HashMap;
use std::io::{self, BufReader, Read, Seek};
use std::ops::ControlFlow;
use std::time::Instant;

use quick_xml::XmlVersion;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::QName;
use quick_xml::reader::Reader;
use zip::ZipArchive;
use zip::result::ZipError;

use crate::{Error, MAX_READ, MAX_TIME};

/// Of open elements. Real documents stay far below.
const MAX_DEPTH: usize = 256;
/// Of what one part points at.
const MAX_LINKS: usize = 100_000;
/// A longer address is left out: every link of the document can name the same one.
const MAX_ADDRESS: usize = 2_000;

/// Names are without their prefix.
pub(crate) enum Token<'a> {
    Open(&'a str, &'a BytesStart<'a>),
    Close(&'a str),
    Text(&'a str),
}

pub(crate) struct Link {
    pub(crate) kind: String,
    /// The part's name in the archive, or an address outside of it.
    pub(crate) target: String,
    pub(crate) is_external: bool,
}

pub(crate) struct Package<R> {
    archive: ZipArchive<R>,
    /// How many more bytes may be read.
    left: u64,
    until: Instant,
}

fn find(element: &BytesStart<'_>, is_wanted: impl Fn(QName<'_>) -> bool) -> Option<String> {
    let found = element
        .attributes()
        .with_checks(false)
        .filter_map(Result::ok)
        .find(|attribute| is_wanted(attribute.key))?;
    let value = found.normalized_value(XmlVersion::Implicit1_0).ok()?;
    Some(value.into_owned())
}

/// An attribute by its name without a prefix.
pub(crate) fn attribute(element: &BytesStart<'_>, name: &str) -> Option<String> {
    find(element, |key| key.local_name().as_ref() == name)
}

/// The id of the link an element points with: `r:id`, whose prefix a file may choose.
pub(crate) fn reference(element: &BytesStart<'_>) -> Option<String> {
    find(element, |key| {
        key.prefix().is_some() && key.local_name().as_ref() == "id"
    })
}

/// `../media/a.png` seen from `ppt/slides`.
fn resolve(folder: &str, target: &str) -> String {
    let (mut path, target) = match target.strip_prefix('/') {
        Some(absolute) => (Vec::new(), absolute),
        None => (
            folder.split('/').filter(|part| !part.is_empty()).collect(),
            target,
        ),
    };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(path.pop()),
            part => path.push(part),
        }
    }
    path.join("/")
}

/// Counts what comes out of the archive, whose own list of sizes may lie. At the limit it ends.
struct Metered<'a, R> {
    part: R,
    left: &'a mut u64,
}

impl<R: Read> Read for Metered<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let room = usize::try_from(*self.left).map_or(buffer.len(), |left| left.min(buffer.len()));
        let read = self.part.read(&mut buffer[..room])?;
        *self.left = self.left.saturating_sub(read as u64);
        Ok(read)
    }
}

impl<R: Read + Seek> Package<R> {
    pub(crate) fn open(document: R) -> Result<Self, Error> {
        Ok(Self {
            archive: ZipArchive::new(document)?,
            left: MAX_READ,
            until: Instant::now() + MAX_TIME,
        })
    }

    /// Reads a part from front to back, without what is inside elements named in `skipped`.
    /// False when the document has no such part.
    pub(crate) fn walk(
        &mut self,
        part: &str,
        skipped: &[&str],
        visit: impl FnMut(Token<'_>) -> ControlFlow<()>,
    ) -> Result<bool, Error> {
        let part = match self.archive.by_name(part) {
            Ok(part) => part,
            Err(ZipError::FileNotFound) => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let left = &mut self.left;
        let walked = walk(Metered { part, left }, self.until, skipped, visit);
        // Then the end was not that of the part.
        if self.left == 0 {
            return Err(Error::TooLarge);
        }
        walked.map(|()| true)
    }

    /// What a part points at, by id.
    pub(crate) fn links(&mut self, part: &str) -> Result<HashMap<String, Link>, Error> {
        let (folder, name) = part.rsplit_once('/').unwrap_or(("", part));
        let list = resolve(folder, &format!("_rels/{name}.rels"));
        let mut links = HashMap::new();
        self.walk(&list, &[], |token| {
            if let Token::Open("Relationship", element) = token
                && let Some(id) = attribute(element, "Id")
                && let Some(target) = attribute(element, "Target")
                && target.len() <= MAX_ADDRESS
                && links.len() < MAX_LINKS
            {
                let is_external = attribute(element, "TargetMode").as_deref() == Some("External");
                let kind = attribute(element, "Type").unwrap_or_default();
                let link = Link {
                    kind: kind.rsplit('/').next().unwrap_or_default().to_owned(),
                    target: if is_external {
                        target
                    } else {
                        resolve(folder, &target)
                    },
                    is_external,
                };
                links.insert(id, link);
            }
            ControlFlow::Continue(())
        })?;
        Ok(links)
    }

    /// The part the document starts with.
    pub(crate) fn main(&mut self) -> Result<String, Error> {
        self.links("")?
            .into_values()
            .find(|link| link.kind == "officeDocument")
            .map(|link| link.target)
            .ok_or(Error::Missing("the document's start"))
    }
}

/// The first part of a kind.
pub(crate) fn of_kind<'a>(links: &'a HashMap<String, Link>, kind: &str) -> Option<&'a str> {
    links
        .values()
        .find(|link| link.kind == kind && !link.is_external)
        .map(|link| link.target.as_str())
}

fn walk(
    part: impl Read,
    until: Instant,
    skipped: &[&str],
    mut visit: impl FnMut(Token<'_>) -> ControlFlow<()>,
) -> Result<(), Error> {
    let mut reader = Reader::from_reader(BufReader::new(part));
    reader.config_mut().expand_empty_elements = true;
    let mut buffer = Vec::new();
    let (mut depth, mut hidden) = (0_usize, 0_usize);
    for count in 1_u64.. {
        if count.is_multiple_of(256) && Instant::now() > until {
            return Err(Error::TooSlow);
        }
        buffer.clear();
        let flow = match reader.read_event_into(&mut buffer)? {
            Event::Eof => break,
            Event::Start(element) => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(Error::TooDeep);
                }
                let name = element.local_name();
                if hidden > 0 || skipped.contains(&name.as_ref()) {
                    hidden += 1;
                    continue;
                }
                visit(Token::Open(name.as_ref(), &element))
            }
            Event::End(element) => {
                depth = depth.saturating_sub(1);
                if hidden > 0 {
                    hidden -= 1;
                    continue;
                }
                visit(Token::Close(element.local_name().as_ref()))
            }
            _ if hidden > 0 => continue,
            Event::Text(text) => visit(Token::Text(&text.xml10_content())),
            Event::CData(text) => visit(Token::Text(&text.xml10_content())),
            Event::GeneralRef(name) => match name.resolve_char_ref()? {
                Some(char) => visit(Token::Text(char.encode_utf8(&mut [0; 4]))),
                // An entity the file defines itself is left out, so none can grow.
                None => visit(Token::Text(
                    resolve_predefined_entity(&name).unwrap_or_default(),
                )),
            },
            _ => continue,
        };
        if flow.is_break() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_stops_at_its_time() {
        let part = "<a/>".repeat(1_000);
        let read = |until| walk(part.as_bytes(), until, &[], |_| ControlFlow::Continue(()));
        assert!(matches!(read(Instant::now()), Err(Error::TooSlow)));
        assert!(read(Instant::now() + MAX_TIME).is_ok());
    }
}
