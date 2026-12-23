//! One lower-case spelling per repository for the remote URLs that name it.

use regex::Regex;
use url::Url;

use crate::driver::{Pattern, pattern};

// Git's `<helper>::<address>` form names a transport helper rather than a host.
pattern!(REMOTE_HELPER, r"(?i)^\s*([a-z][a-z0-9+.-]*)::((?s).*)$");
pattern!(URL_SCHEME, r"(?i)^(?:ssh|https?|git)://");
pattern!(DRIVE_PREFIX, r"(?i)^[a-z]:");
pattern!(
    SCP_STYLE,
    r"(?i)^(?:[^-@/\\:\s][^/\\:\s]*@)?(\[[0-9a-f:.]+\]|[^@:/\\\s\[\]]+):/?((?:[^/\s]| )+(?:/+(?:[^/\s]| )+)+)$"
);
pattern!(REPEATED_SLASHES, r"/+");
pattern!(ANY_URL, r"^([a-z][a-z0-9+.-]*)://(?:([^/?#]*)@)?([^?#]*)");

fn captures<'t>(pattern: &Pattern, text: &'t str) -> Option<regex::Captures<'t>> {
    pattern
        .as_ref()
        .and_then(|regex: &Regex| regex.captures(text))
}

fn strip_git_suffix(path: &str) -> &str {
    let split = path.len().saturating_sub(4);
    match path.get(split..) {
        Some(suffix) if suffix.eq_ignore_ascii_case(".git") => &path[..split],
        _ => path,
    }
}

fn lower_case_remote(value: &str) -> String {
    strip_git_suffix(value.trim().trim_end_matches('/')).to_lowercase()
}

/// `decodeURIComponent`: `None` for a malformed escape.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let digit = |offset: usize| {
                bytes
                    .get(at + offset)
                    .and_then(|byte| char::from(*byte).to_digit(16))
            };
            let value = digit(1)? * 16 + digit(2)?;
            decoded.push(u8::try_from(value).ok()?);
            at += 3;
        } else {
            decoded.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

/// `encodeURIComponent`.
fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            for nibble in [byte >> 4, byte & 15] {
                encoded.push(char::from_digit(u32::from(nibble), 16).unwrap_or('0'));
            }
        }
    }
    encoded
}

/// Remotes, browsers and agents escape a name differently, and keys are compared as text.
fn canonical_path(path: &str) -> String {
    path.split('/')
        .map(|segment| match percent_decode(segment) {
            // Lowercase before encoding: lowercasing an escape never reaches the letter.
            Some(decoded) => percent_encode(&decoded.to_lowercase()).to_lowercase(),
            None => segment.to_lowercase(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// A non-ASCII host in punycode.
fn ascii_host(host: &str) -> String {
    percent_decode(host)
        .filter(|decoded| !decoded.is_ascii())
        .and_then(|decoded| Url::parse(&format!("https://{decoded}")).ok())
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| host.to_owned())
}

/// The host and repository path, without a port; `None` when the remote names no host.
fn parse_remote_repository(value: &str) -> Option<(String, String)> {
    let normalized = lower_case_remote(value);
    if captures(&URL_SCHEME, &normalized).is_some() {
        let url = Url::parse(&value.trim().to_lowercase()).ok()?;
        let path = canonical_path(url.path().trim_end_matches('/'));
        let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if let Some(host) = url.host_str().filter(|host| !host.is_empty())
            && segments.len() > 1
        {
            let joined = segments.join("/");
            return Some((
                ascii_host(host),
                strip_git_suffix(&joined).trim_end_matches('/').to_owned(),
            ));
        }
    }
    // A userless one-letter prefix is a Windows drive, not an SCP host.
    if captures(&DRIVE_PREFIX, &normalized).is_some() {
        return None;
    }
    let found = captures(&SCP_STYLE, &normalized)?;
    let host = found.get(1)?.as_str();
    let path = REPEATED_SLASHES
        .as_ref()?
        .replace_all(found.get(2)?.as_str(), "/");
    let path = canonical_path(&path);
    let path = strip_git_suffix(&path).trim_end_matches('/').to_owned();
    if !host.starts_with('[') {
        return Some((ascii_host(host), path));
    }
    // Spell an IPv6 host as the URL branch does.
    let url = Url::parse(&format!("ssh://{host}")).ok()?;
    Some((url.host_str()?.to_owned(), path))
}

/// `host/path` for a remote that names a host, otherwise the remote itself, lower case. A URL it
/// cannot parse keeps no password, query or fragment, and a user only over SSH.
#[must_use]
pub fn normalize_git_remote_url(value: &str) -> String {
    if let Some(helper) = captures(&REMOTE_HELPER, value) {
        // A helper's address may carry a login, so it is keyed like any other.
        return format!(
            "{}::{}",
            helper[1].to_lowercase(),
            normalize_git_remote_url(&helper[2])
        );
    }
    if let Some((host, path)) = parse_remote_repository(value) {
        return format!("{host}/{path}");
    }
    let remote = lower_case_remote(value);
    let Some(url) = captures(&ANY_URL, &remote) else {
        return remote;
    };
    let scheme = &url[1];
    let userinfo = url.get(2).map_or("", |m| m.as_str());
    let user = userinfo.split(':').next().unwrap_or_default();
    let login = if scheme == "ssh" && !user.is_empty() {
        format!("{user}@")
    } else {
        String::new()
    };
    lower_case_remote(&format!("{scheme}://{login}{}", &url[3]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spells_one_repository_one_way() {
        for url in [
            "git@github.com:Owner/Repo.git",
            "https://user:secret@GitHub.com/owner/repo/",
            "ssh://git@github.com:22/owner/repo.git",
            "git://github.com/owner/repo",
        ] {
            assert_eq!(
                normalize_git_remote_url(url),
                "github.com/owner/repo",
                "{url}"
            );
        }
        assert_eq!(
            normalize_git_remote_url("https://host/a%20(b)/c"),
            normalize_git_remote_url("https://host/a%20%28b%29/c")
        );
        assert_eq!(normalize_git_remote_url("C:\\Repos\\X.git"), "c:\\repos\\x");
        assert_eq!(
            normalize_git_remote_url("https://me:token@host/x?y#z"),
            "https://host/x"
        );
        assert_eq!(
            normalize_git_remote_url("Helper::git@h.io:a/b.git"),
            "helper::h.io/a/b"
        );
    }
}
