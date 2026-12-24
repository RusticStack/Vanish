//! The local images of a page, put into it: a page that is shown elsewhere can load no file.

use std::fs::File;
use std::io::{self, Read as _};
use std::ops::Range;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use indexmap::IndexMap;
use percent_encoding::percent_decode_str;
use vanish_workspace::paths::is_network_path;

use super::tags::{ATTRIBUTE, decoded, tags};
use super::{MAX_IMAGE_BYTES, MAX_PAGE_BYTES, PageError};

const TYPES: [(&str, &str); 9] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("svg", "image/svg+xml"),
    ("bmp", "image/bmp"),
    ("ico", "image/x-icon"),
];
/// Text a reader sees, never the address of an image.
const SEEN: [&str; 5] = [
    "title",
    "alt",
    "placeholder",
    "aria-label",
    "aria-description",
];
const LONGEST_PATH: usize = 2048;

fn type_of(path: &str) -> Option<&'static str> {
    let (_, extension) = path.rsplit_once('.')?;
    TYPES
        .iter()
        .find(|(known, _)| extension.eq_ignore_ascii_case(known))
        .map(|(_, kind)| *kind)
}

fn without<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| text.get(prefix.len()..))
        .flatten()
}

fn has_drive(text: &str) -> bool {
    matches!(text.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

/// Whether an absolute path or its `file:` address begins here. Two slashes name a computer.
fn is_local(text: &str) -> bool {
    let rooted = |text: &str| {
        text.strip_prefix('/')
            .is_some_and(|rest| !rest.starts_with(['/', '\\']))
    };
    match without(text, "file://") {
        Some(rest) => rooted(rest),
        None => rooted(text) || has_drive(text),
    }
}

/// How much of `text` names an image: all of it, or up to the `#` that picks a part of an SVG.
fn image_length(text: &str) -> Option<usize> {
    if text.contains(['\r', '\n']) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let length = match lower.find(".svg#") {
        Some(at) => at + ".svg".len(),
        None => type_of(text).map(|_| text.len())?,
    };
    (length <= LONGEST_PATH).then_some(length)
}

/// The images named between quotes or in `url(…)`.
fn named(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(rest) = text.get(from..) {
        let quote = rest.find(['"', '\'', '`']);
        let unquoted = rest.get(..quote.unwrap_or(rest.len())).unwrap_or_default();
        let address = unquoted
            .match_indices('(')
            .map(|(at, _)| at)
            .find(|at| {
                at.checked_sub(3)
                    .and_then(|start| rest.get(start..*at))
                    .is_some_and(|name| name.eq_ignore_ascii_case("url"))
            });
        let (start, ends): (usize, &[char]) = if let Some(at) = address {
            let after = rest.get(at + 1..).unwrap_or_default();
            let space = after.len() - after.trim_start().len();
            (
                from + at + 1 + space,
                &[')', '(', '"', '\'', '`', '\r', '\n'],
            )
        } else if let Some(at) = quote {
            let ends: &[char] = match rest.as_bytes().get(at) {
                Some(b'"') => &['"'],
                Some(b'\'') => &['\''],
                _ => &['`'],
            };
            (from + at + 1, ends)
        } else {
            break;
        };
        from = start;
        let path = text.get(start..).unwrap_or_default();
        if !is_local(path) {
            continue;
        }
        let Some(end) = path.find(ends) else {
            continue;
        };
        if address.is_some() && !path[end..].starts_with(')') {
            continue;
        }
        if let Some(length) = image_length(path[..end].trim_end()) {
            found.push(start..start + length);
            from = start + end + 1;
        }
    }
    found
}

struct Reference {
    at: Range<usize>,
    path: String,
}

fn references(html: &str) -> Vec<Reference> {
    let mut found = Vec::new();
    for tag in tags(html).filter(|tag| !tag.closing) {
        let source = html.get(tag.at.clone()).unwrap_or_default();
        let mut shown = source.as_bytes().to_vec();
        for attribute in ATTRIBUTE.captures_iter(source) {
            let (Some(name), Some(value)) = (attribute.get(1), attribute.get(2)) else {
                continue;
            };
            if SEEN
                .iter()
                .any(|seen| name.as_str().eq_ignore_ascii_case(seen))
                && let Some(value) = shown.get_mut(value.range())
            {
                value.fill(b' ');
            }
        }
        // Whole attribute values were blanked, so it is still text.
        let shown = String::from_utf8(shown).unwrap_or_default();
        for at in named(&shown) {
            let raw = shown.get(at.clone()).unwrap_or_default();
            let path = decoded(raw).into_owned();
            if path == raw || !is_network_path(&path) {
                found.push(Reference {
                    at: tag.at.start + at.start..tag.at.start + at.end,
                    path,
                });
            }
        }
        if let Some(code) = tag.code {
            let text = html.get(code.clone()).unwrap_or_default();
            found.extend(named(text).into_iter().map(|at| Reference {
                path: text.get(at.clone()).unwrap_or_default().to_owned(),
                at: code.start + at.start..code.start + at.end,
            }));
        }
    }
    found
}

/// The files a path or `file:` address can mean: an address with its escapes read first, a path
/// as it is written first.
pub(super) fn files_of(reference: &str) -> Vec<String> {
    let address = without(reference, "file://");
    let local = match address {
        Some(rest) => match rest.strip_prefix('/') {
            Some(path) if has_drive(path) => path,
            _ => rest,
        },
        None => reference,
    };
    // In a string of a script the backslashes of a path are written twice.
    let local = if has_drive(local) {
        local.replace("\\\\", "\\")
    } else {
        local.to_owned()
    };
    let read = percent_decode_str(&local).decode_utf8();
    let read = read.map_or_else(|_| local.clone(), |read| read.into_owned());
    let mut files = if address.is_some() {
        vec![read, local]
    } else {
        vec![local, read]
    };
    files.dedup();
    files.retain(|file| {
        !file.contains('\0') && !is_network_path(file) && without(file, "file:").is_none()
    });
    files
}

/// `None` for a file above `limit`, also when it grows while it is read.
pub(super) fn bytes_of(file: &str, limit: u64) -> io::Result<Option<Vec<u8>>> {
    // Opening something else, such as a pipe, could wait for ever.
    if !std::fs::metadata(file)?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = Vec::new();
    File::open(file)?.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// By its bytes: a renamed file is no image.
fn is_image(bytes: &[u8]) -> bool {
    let at = |range: Range<usize>| bytes.get(range).unwrap_or_default();
    bytes.starts_with(b"\x89PNG")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF8")
        || bytes.starts_with(b"\0\0\x01\0")
        || (bytes.starts_with(b"BM") && at(6..10) == [0; 4])
        || (bytes.starts_with(b"RIFF") && at(8..12) == b"WEBP")
        || (at(4..8) == b"ftyp" && [&b"avif"[..], b"avis", b"mif1"].contains(&at(8..12)))
        || is_svg(&String::from_utf8_lossy(
            bytes.get(..4096).unwrap_or(bytes),
        ))
}

/// What follows a doctype: its declarations, in brackets, have quotes and ends of their own.
fn after_doctype(inside: &str) -> Option<&str> {
    let mut brackets = false;
    let mut rest = inside;
    loop {
        let at = rest.find(['"', '\'', '[', ']', '>', '<'])?;
        let (found, after) = rest.get(at..)?.split_at_checked(1)?;
        rest = match found {
            "\"" | "'" => after.split_once(found)?.1,
            "<" if after.starts_with("!--") => after.split_once("-->")?.1,
            ">" if !brackets => return Some(after),
            _ => {
                brackets = (brackets || found == "[") && found != "]";
                after
            }
        };
    }
}

/// Whether the first element is `svg`, behind declarations, comments and a doctype.
fn is_svg(text: &str) -> bool {
    let mut rest = text.trim_start_matches('\u{feff}');
    loop {
        rest = rest.trim_start();
        let after = if let Some(inside) = rest.strip_prefix("<?") {
            inside.split_once("?>").map(|(_, after)| after)
        } else if let Some(inside) = rest.strip_prefix("<!--") {
            inside.split_once("-->").map(|(_, after)| after)
        } else if let Some(inside) = without(rest, "<!doctype") {
            after_doctype(inside)
        } else {
            return rest.strip_prefix("<svg").is_some_and(|after| {
                after.starts_with([' ', '\t', '\r', '\n', '/', '>'])
            });
        };
        match after {
            Some(after) => rest = after,
            None => return false,
        }
    }
}

enum Image {
    Missing,
    Found { file: String, size: u64 },
}

fn find(path: &str) -> Image {
    for file in files_of(path) {
        if let Ok(found) = std::fs::metadata(&file)
            && found.is_file()
        {
            let size = found.len();
            return Image::Found { file, size };
        }
    }
    Image::Missing
}

fn prefix(path: &str) -> String {
    let kind = type_of(path).unwrap_or("application/octet-stream");
    format!("data:{kind};base64,")
}

/// The page with its images in it, and the paths of those that could not be read. A place `at`
/// in the page moves along.
pub(super) fn inline(
    html: &str,
    allowed: bool,
    at: &mut usize,
) -> Result<(String, Vec<String>), PageError> {
    let references = references(html);
    let mut images: IndexMap<&str, Option<String>> = IndexMap::new();
    for reference in &references {
        images.insert(&reference.path, None);
    }
    if !allowed && !images.is_empty() {
        let paths = images.keys().map(|path| (*path).to_owned()).collect();
        return Err(PageError::LocalImagesDenied(paths));
    }
    let too_large = |path: &str, size| PageError::ImageTooLarge(path.to_owned(), size);
    let mut files = IndexMap::new();
    for path in images.keys() {
        if let Image::Found { file, size } = find(path) {
            if size > MAX_IMAGE_BYTES {
                return Err(too_large(path, size));
            }
            files.insert(*path, (file, size));
        }
    }
    // Before anything is read: the size the page would have.
    let mut size = html.len() as u64;
    for reference in &references {
        if let Some((_, bytes)) = files.get(reference.path.as_str()) {
            size += prefix(&reference.path).len() as u64 + bytes.div_ceil(3) * 4;
            size -= reference.at.len() as u64;
        }
    }
    if size > MAX_PAGE_BYTES {
        return Err(PageError::TooLarge(size));
    }
    for (path, (file, _)) in &files {
        match bytes_of(file, MAX_IMAGE_BYTES) {
            Ok(Some(bytes)) if is_image(&bytes) => {
                let image = format!("{}{}", prefix(path), STANDARD.encode(&bytes));
                images.insert(path, Some(image));
            }
            Ok(None) => return Err(too_large(path, MAX_IMAGE_BYTES + 1)),
            _ => {}
        }
    }
    let mut page = String::with_capacity(html.len());
    let (mut from, entry) = (0, *at);
    for reference in &references {
        let Some(Some(image)) = images.get(reference.path.as_str()) else {
            continue;
        };
        page.push_str(html.get(from..reference.at.start).unwrap_or_default());
        page.push_str(image);
        from = reference.at.end;
        if from <= entry {
            *at = *at + image.len() - reference.at.len();
        }
    }
    page.push_str(html.get(from..).unwrap_or_default());
    if page.len() as u64 > MAX_PAGE_BYTES {
        return Err(PageError::TooLarge(page.len() as u64));
    }
    let missing = images
        .iter()
        .filter(|(_, image)| image.is_none())
        .map(|(path, _)| (*path).to_owned())
        .collect();
    Ok((page, missing))
}
