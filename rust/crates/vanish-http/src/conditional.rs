//! Conditional requests: whether the copy a client holds is still current.

/// `If-None-Match` compares weakly (RFC 9110 §13.1.2).
#[must_use]
pub fn matches_if_none_match(value: &str, etag: &str) -> bool {
    fn strong(tag: &str) -> &str {
        tag.strip_prefix("W/").unwrap_or(tag)
    }
    let target = strong(etag);
    value
        .split(',')
        .map(str::trim)
        .any(|candidate| candidate == "*" || strong(candidate) == target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validators_match_weakly() {
        let etag = "W/\"ff-10\"";
        assert!(matches_if_none_match("\"ff-10\"", etag));
        assert!(matches_if_none_match("\"a\", W/\"ff-10\"", etag));
        assert!(matches_if_none_match("*", etag));
        assert!(!matches_if_none_match("\"ff-11\"", etag));
    }
}
