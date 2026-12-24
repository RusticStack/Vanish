//! Conditional requests: whether the copy a client holds is still current.

use std::time::{SystemTime, UNIX_EPOCH};

use http::{HeaderMap, header};

/// `If-None-Match` compares weakly (RFC 9110 §13.1.2).
#[must_use]
pub fn matches_if_none_match(value: &str, etag: &str) -> bool {
    let strong = |tag: &str| tag.strip_prefix("W/").unwrap_or(tag).to_owned();
    value
        .split(',')
        .map(str::trim)
        .any(|candidate| candidate == "*" || strong(candidate) == strong(etag))
}

/// Whether the client's copy is current, so `304` answers it. `If-None-Match` takes precedence
/// over `If-Modified-Since`.
#[must_use]
pub fn matches_conditional_headers(
    headers: &HeaderMap,
    etag: Option<&str>,
    modified: Option<SystemTime>,
) -> bool {
    let header = |name| {
        headers
            .get(name)
            .and_then(|value: &http::HeaderValue| value.to_str().ok())
    };
    if let Some(value) = header(header::IF_NONE_MATCH) {
        return etag.is_some_and(|etag| matches_if_none_match(value, etag));
    }
    let (Some(since), Some(modified)) = (
        header(header::IF_MODIFIED_SINCE).and_then(|value| httpdate::parse_http_date(value).ok()),
        modified,
    ) else {
        return false;
    };
    // The header has whole seconds only.
    let seconds = |time: SystemTime| time.duration_since(UNIX_EPOCH).map(|since| since.as_secs());
    matches!((seconds(modified), seconds(since)), (Ok(modified), Ok(since)) if modified <= since)
}

/// A weak validator from a file's size and modification time.
#[must_use]
pub fn weak_file_etag(prefix: &str, size: u64, modified: Option<SystemTime>) -> String {
    let millis = modified
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_millis());
    format!("W/\"{prefix}{size:x}-{millis:x}\"")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn validators_match_weakly_and_take_precedence() {
        let etag = weak_file_etag("", 255, Some(UNIX_EPOCH + Duration::from_millis(16)));
        assert_eq!(etag, "W/\"ff-10\"");
        assert!(matches_if_none_match("\"ff-10\"", &etag));
        assert!(matches_if_none_match("\"a\", W/\"ff-10\"", &etag));
        assert!(matches_if_none_match("*", &etag));
        assert!(!matches_if_none_match("\"ff-11\"", &etag));

        let modified = UNIX_EPOCH + Duration::from_secs(1_000);
        let mut headers = HeaderMap::new();
        headers.insert(
            header::IF_MODIFIED_SINCE,
            httpdate::fmt_http_date(modified).parse().unwrap(),
        );
        assert!(matches_conditional_headers(&headers, None, Some(modified)));
        assert!(!matches_conditional_headers(
            &headers,
            None,
            Some(modified + Duration::from_secs(1))
        ));
        headers.insert(header::IF_NONE_MATCH, "\"other\"".parse().unwrap());
        assert!(!matches_conditional_headers(
            &headers,
            Some(&etag),
            Some(modified)
        ));
    }
}
