//! The HTTP answer for a resolved asset: types, sandbox policies, caching and ranges.
//! The body is a file to stream; only small preview files are read into memory.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use crate::assets::{RenderIntent, ResolvedAsset, encode_component};
use crate::media::{extension, preview_mime_type};

/// Workspace dependencies this small are hashed for their ETag.
const PREVIEW_ETAG_MAX_BYTES: u64 = 5 * 1024 * 1024;
const HTML: &str = "text/html; charset=utf-8";
/// An opaque origin: scripts run without cookies, storage or API access, and no modals.
const HTML_POLICY: &str = "sandbox allow-scripts allow-forms allow-popups allow-downloads";
const XML_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

#[derive(Debug, Clone, Copy, Default)]
pub struct Request<'a> {
    pub head: bool,
    pub range: Option<&'a str>,
    /// An `If-Range` cannot be validated, so it gets the whole file.
    pub if_range: bool,
    pub if_none_match: Option<&'a str>,
}

#[derive(Debug)]
pub enum Body {
    Empty,
    Bytes(Vec<u8>),
    File(io::Take<File>),
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
}

impl Response {
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn set(&mut self, name: &'static str, value: impl Into<String>) {
        self.headers.retain(|(n, _)| *n != name);
        self.headers.push((name, value.into()));
    }
}

fn is_mime_type(value: &str) -> bool {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_!#$&^.+-".contains(&b))
    };
    value
        .split_once('/')
        .is_some_and(|(kind, subtype)| token(kind) && token(subtype))
}

fn is_xml(mime_type: &str) -> bool {
    let lower = mime_type.to_ascii_lowercase();
    lower.ends_with("+xml") || lower.ends_with("/xml") || lower.contains("/xml-")
}

fn inline_mime_type(path: &str, claimed: Option<&str>) -> String {
    let claimed = claimed
        .and_then(|claimed| claimed.split(';').next())
        .map(|claimed| claimed.trim().to_ascii_lowercase())
        .filter(|claimed| is_mime_type(claimed));
    claimed.unwrap_or_else(|| {
        let extension = extension(path);
        preview_mime_type(&extension)
            .unwrap_or(match extension.as_str() {
                ".css" => "text/css",
                ".js" | ".mjs" => "text/javascript",
                ".otf" => "font/otf",
                ".ttf" => "font/ttf",
                ".woff" => "font/woff",
                ".woff2" => "font/woff2",
                ".txt" => "text/plain",
                ".json" => "application/json",
                ".xml" => "application/xml",
                _ => "application/octet-stream",
            })
            .to_owned()
    })
}

#[must_use]
pub fn content_disposition(file_name: Option<&str>) -> String {
    let Some(name) = file_name else {
        return "attachment".to_owned();
    };
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || c == '"' || c == '\\' {
                '_'
            } else {
                c
            }
        })
        .collect();
    let chars: Vec<char> = name.chars().collect();
    // Some clients decode percent escapes in the plain name, so those are replaced too.
    let ascii: String = chars
        .iter()
        .enumerate()
        .map(|(at, &c)| {
            let escape = c == '%'
                && chars
                    .get(at + 1..at + 3)
                    .is_some_and(|next| next.iter().all(char::is_ascii_hexdigit));
            if !(' '..='~').contains(&c) || escape {
                '_'
            } else {
                c
            }
        })
        .collect();
    if ascii == name {
        format!("attachment; filename=\"{ascii}\"")
    } else {
        let extended = encode_component(&name, "-_.!~");
        format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{extended}")
    }
}

fn base_headers(asset: &ResolvedAsset) -> Response {
    let mut response = Response {
        status: 200,
        headers: Vec::new(),
        body: Body::Empty,
    };
    response.set("Cache-Control", "private, max-age=3600");
    response.set("X-Content-Type-Options", "nosniff");
    if asset.download {
        response.set(
            "Content-Disposition",
            content_disposition(asset.file_name.as_deref()),
        );
        response.set("Content-Security-Policy", "default-src 'none'; sandbox");
        let safe = asset.mime_type.as_deref().filter(|mime| {
            is_mime_type(mime) && !mime.eq_ignore_ascii_case("text/html") && !is_xml(mime)
        });
        response.set("Content-Type", safe.unwrap_or("application/octet-stream"));
        return response;
    }
    let mime_type = inline_mime_type(&asset.path, asset.mime_type.as_deref());
    if mime_type == "text/html" {
        response.set("Content-Type", HTML);
        response.set("Content-Security-Policy", HTML_POLICY);
    } else {
        if is_xml(&mime_type) {
            response.set("Content-Security-Policy", XML_POLICY);
        }
        response.set("Content-Type", mime_type);
    }
    response
}

#[derive(Debug, PartialEq, Eq)]
enum Range {
    Unsatisfiable,
    Bytes { start: u64, end: u64 },
}

/// A single `bytes=` range; `None` asks for the whole file.
fn byte_range(header: &str, size: u64) -> Option<Range> {
    let header = header.trim();
    let spec = header
        .get(..6)
        .filter(|unit| unit.eq_ignore_ascii_case("bytes="))
        .map(|_| &header[6..])?;
    let (first, last) = spec.split_once('-')?;
    let number = |text: &str| -> Option<Option<u64>> {
        if text.is_empty() {
            return Some(None);
        }
        text.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| Some(text.parse().unwrap_or(u64::MAX)))
    };
    let (first, last) = (number(first)?, number(last)?);
    let (start, end) = match (first, last) {
        (None, None) => return None,
        (Some(first), Some(last)) if last < first => return None,
        _ if size == 0 => return Some(Range::Unsatisfiable),
        (Some(first), _) if first >= size => return Some(Range::Unsatisfiable),
        (Some(first), last) => (first, last.map_or(size - 1, |last| last.min(size - 1))),
        (None, Some(0)) => return Some(Range::Unsatisfiable),
        (None, Some(last)) => (size.saturating_sub(last), size - 1),
    };
    Some(Range::Bytes { start, end })
}

fn matches_etag(if_none_match: Option<&str>, etag: &str) -> bool {
    let target = etag.strip_prefix("W/").unwrap_or(etag);
    if_none_match.is_some_and(|header| {
        header.trim() == "*"
            || header.split(',').any(|tag| {
                let tag = tag.trim();
                tag.strip_prefix("W/")
                    .or_else(|| tag.strip_prefix("w/"))
                    .unwrap_or(tag)
                    == target
            })
    })
}

fn content_range(start: u64, end: u64, size: u64) -> String {
    format!("bytes {start}-{end}/{size}")
}

/// A preview dependency read whole, so its ETag follows the bytes and not the clock.
fn hashed(mut response: Response, bytes: Vec<u8>, request: Request<'_>, ranges: bool) -> Response {
    let hash: String = Sha256::digest(&bytes)
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect();
    let etag = format!("W/\"fp-{hash}\"");
    if matches_etag(request.if_none_match, &etag) {
        response.status = 304;
        response.set("ETag", etag);
        response.set("Vary", "Accept-Encoding");
        return response;
    }
    if ranges {
        response.set("Accept-Ranges", "bytes");
    }
    let size = bytes.len() as u64;
    let range = request
        .range
        .filter(|_| ranges && !request.head && !request.if_range)
        .and_then(|header| byte_range(header, size));
    match range {
        Some(Range::Unsatisfiable) => {
            response.status = 416;
            response.set("Content-Range", format!("bytes */{size}"));
        }
        Some(Range::Bytes { start, end }) => {
            response.status = 206;
            response.set("Content-Range", content_range(start, end, size));
            let part = bytes
                .get(start as usize..=end as usize)
                .unwrap_or_default()
                .to_vec();
            response.set("Content-Length", part.len().to_string());
            response.body = Body::Bytes(part);
        }
        None => {
            response.set("ETag", etag);
            response.set("Content-Length", size.to_string());
            if !request.head {
                response.body = Body::Bytes(bytes);
            }
        }
    }
    response
}

fn read_bounded(file: &mut File) -> io::Result<Option<Vec<u8>>> {
    if file.metadata()?.len() > PREVIEW_ETAG_MAX_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(PREVIEW_ETAG_MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > PREVIEW_ETAG_MAX_BYTES {
        file.rewind()?;
        return Ok(None);
    }
    Ok(Some(bytes))
}

/// The answer for a GET or HEAD. `preview_script` is appended to an HTML file preview.
pub fn respond(
    asset: ResolvedAsset,
    request: Request<'_>,
    preview_script: &[u8],
) -> io::Result<Response> {
    let mut response = base_headers(&asset);
    let preview = asset.render_intent == Some(RenderIntent::FilePreview);
    if preview {
        // The URL stays the same while the file changes, so a reload must revalidate.
        response.set("Cache-Control", "private, no-cache");
    }
    let media = |mime: Option<&str>| {
        mime.is_some_and(|m| {
            let m = m.to_ascii_lowercase();
            m.starts_with("audio/") || m.starts_with("video/")
        })
    };
    let claimed_media = media(asset.mime_type.as_deref());
    if claimed_media {
        response.set("Cache-Control", "private, no-store");
    }
    let verified = asset.file.is_some();
    let mut file = match asset.file {
        Some(mut file) => {
            file.seek(SeekFrom::Start(0))?;
            file
        }
        None => File::open(&asset.path)?,
    };
    let range_header = request.range.filter(|_| !request.head && !request.if_range);
    let html = preview && !asset.download && response.header("Content-Type") == Some(HTML);
    if html {
        if let Some(mut bytes) = read_bounded(&mut file)? {
            bytes.extend_from_slice(preview_script);
            return Ok(hashed(response, bytes, request, false));
        }
    } else if preview
        && !verified
        && !claimed_media
        && !media(response.header("Content-Type"))
        && (range_header.is_none() || request.if_none_match.is_some())
        && let Some(bytes) = read_bounded(&mut file)?
    {
        return Ok(hashed(response, bytes, request, true));
    }
    let info = file.metadata()?;
    let size = info.len();
    if !claimed_media
        && !preview
        && let Ok(modified) = info.modified()
    {
        let millis = modified
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        let etag = format!("W/\"{size:x}-{millis:x}\"");
        response.set("Last-Modified", httpdate::fmt_http_date(modified));
        response.set("ETag", etag.clone());
        // Only the ETag revalidates: two writes in one second share an HTTP date.
        if matches_etag(request.if_none_match, &etag) {
            response.status = 304;
            response.set("Vary", "Accept-Encoding");
            return Ok(response);
        }
    }
    response.set("Accept-Ranges", "bytes");
    let (mut start, mut length) = (0, size);
    match range_header.and_then(|header| byte_range(header, size)) {
        Some(Range::Unsatisfiable) => {
            response.status = 416;
            response.set("Content-Range", format!("bytes */{size}"));
            return Ok(response);
        }
        Some(Range::Bytes { start: from, end }) => {
            response.status = 206;
            response.set("Content-Range", content_range(from, end, size));
            (start, length) = (from, end - from + 1);
        }
        None => {}
    }
    response.set("Content-Length", length.to_string());
    if !request.head {
        file.seek(SeekFrom::Start(start))?;
        response.body = Body::File(file.take(length));
    }
    Ok(response)
}
