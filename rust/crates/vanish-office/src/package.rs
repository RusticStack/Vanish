//! The archive of an Office document: its XML parts and how they point at each other.

use std::collections::HashMap;
use std::io::{BufReader, Read, Seek};
use std::ops::ControlFlow;

use quick_xml::XmlVersion;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use zip::ZipArchive;
use zip::result::ZipError;

use crate::{Error, MAX_EXPANDED, MAX_READ};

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
}

/// An attribute by its name; one with a prefix must match with it.
pub(crate) fn attribute(element: &BytesStart<'_>, name: &str) -> Option<String> {
    let found = element
        .attributes()
        .with_checks(false)
        .filter_map(Result::ok)
        .find(|attribute| {
            attribute.key.as_ref() == name || attribute.key.local_name().as_ref() == name
        })?;
    let value = found.normalized_value(XmlVersion::Implicit1_0).ok()?;
    Some(value.into_owned())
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

impl<R: Read + Seek> Package<R> {
    pub(crate) fn open(document: R) -> Result<Self, Error> {
        let archive = ZipArchive::new(document)?;
        if archive
            .decompressed_size()
            .is_some_and(|size| size > u128::from(MAX_EXPANDED))
        {
            return Err(Error::TooLarge);
        }
        Ok(Self {
            archive,
            left: MAX_READ,
        })
    }

    /// Reads a part from front to back, without what is inside elements named in `skipped`.
    /// False when the document has no such part.
    pub(crate) fn walk(
        &mut self,
        part: &str,
        skipped: &[&str],
        mut visit: impl FnMut(Token<'_>) -> ControlFlow<()>,
    ) -> Result<bool, Error> {
        if self.left == 0 {
            return Err(Error::TooLarge);
        }
        let file = match self.archive.by_name(part) {
            Ok(file) => file,
            Err(ZipError::FileNotFound) => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        // The sizes in the archive's list may lie.
        let room = self.left.min(MAX_EXPANDED);
        let mut reader = Reader::from_reader(BufReader::new(file.take(room)));
        reader.config_mut().expand_empty_elements = true;
        let mut buffer = Vec::new();
        let mut hidden = 0_u32;
        loop {
            buffer.clear();
            let flow = match reader.read_event_into(&mut buffer)? {
                Event::Eof => break,
                Event::Start(element) => {
                    let name = element.local_name();
                    if hidden > 0 || skipped.contains(&name.as_ref()) {
                        hidden += 1;
                        continue;
                    }
                    visit(Token::Open(name.as_ref(), &element))
                }
                Event::End(_) if hidden > 0 => {
                    hidden -= 1;
                    continue;
                }
                Event::End(element) => visit(Token::Close(element.local_name().as_ref())),
                _ if hidden > 0 => continue,
                Event::Text(text) => visit(Token::Text(&text.xml10_content())),
                Event::CData(text) => visit(Token::Text(&text.xml10_content())),
                Event::GeneralRef(name) => match name.resolve_char_ref()? {
                    Some(char) => visit(Token::Text(char.encode_utf8(&mut [0; 4]))),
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
        self.left = self.left.saturating_sub(reader.buffer_position());
        Ok(true)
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
