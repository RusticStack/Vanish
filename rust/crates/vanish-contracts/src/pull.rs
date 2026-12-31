//! Pull request pages name an instance and a repository. Parsing one grants no access to the host.

pub mod chains;

use url::{Host, Position, Url};

use crate::check::{self, Rule};

/// A pull request independent of the particular tab, query or fragment that was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullPage {
    /// GitHub's host, or the full Gitea instance root including any base path.
    pub host: String,
    /// `owner/name`, with the spelling of the page.
    pub repository: String,
    pub number: u64,
    pub url: String,
}

/// Gitea roots carry a scheme and a case-sensitive path. GitHub keys are host names.
#[must_use]
pub fn is_instance(host: &str) -> bool {
    host.starts_with("https://") || host.starts_with("http://")
}

/// For stored links and watch identifiers. A parsed root already has a canonical authority.
#[must_use]
pub fn host_key(host: &str) -> String {
    host_key_with_capacity(host, 0)
}

fn host_key_with_capacity(host: &str, extra: usize) -> String {
    let host = host.trim();
    let mut key = String::with_capacity(host.len() + extra);
    if is_instance(host) {
        key.push_str(host.trim_end_matches('/'));
    } else {
        key.push_str(host);
        key.make_ascii_lowercase();
    }
    key
}

/// Compare stored hosts without allocating in the chat event path.
#[must_use]
pub fn same_host(left: &str, right: &str) -> bool {
    let (left, right) = (left.trim(), right.trim());
    if is_instance(left) || is_instance(right) {
        left.trim_end_matches('/') == right.trim_end_matches('/')
    } else {
        left.eq_ignore_ascii_case(right)
    }
}

/// Formats a page from an already resolved instance, repository and number.
#[must_use]
pub fn page_url(host: &str, repository: &str, number: u64) -> String {
    if is_instance(host) {
        format!("{}/{repository}/pulls/{number}", host.trim_end_matches('/'))
    } else {
        format!("https://{host}/{repository}/pull/{number}")
    }
}

/// A positive pull request number that survives a round trip through the wire.
#[must_use]
pub fn valid_number(number: u64) -> bool {
    number > 0 && check::int(number, &[Rule::SafeInt]).is_ok()
}

/// Reads the decimal form used in a page address or checkout command.
#[must_use]
pub fn parse_number(text: &str) -> Option<u64> {
    if text.starts_with('0') || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|&n| valid_number(n))
}

fn segment(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'))
}

fn address(value: &str) -> Option<(Url, Vec<&str>)> {
    if !value.bytes().all(|b| b.is_ascii_graphic()) || value.contains(['?', '#', '@', '%', '\\']) {
        return None;
    }
    let remainder = value.split_once("://")?.1;
    let (authority, path) = remainder.split_once('/').unwrap_or((remainder, ""));
    let url = Url::parse(value).ok()?;
    let default_port = match url.scheme() {
        "http" => ":80",
        "https" => ":443",
        _ => return None,
    };
    if let Host::Domain(domain) = url.host()?
        && domain.split('.').any(|label| {
            label.is_empty()
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
    {
        return None;
    }
    // URL parsing can silently resolve dot segments, alternate numeric hosts and
    // empty user information. Accept only case and default port normalization.
    let host = &url[Position::BeforeHost..Position::AfterPort];
    if !authority
        .strip_suffix(default_port)
        .unwrap_or(authority)
        .eq_ignore_ascii_case(host)
        || url.port() == Some(0)
        || url.path().strip_prefix('/')? != path
    {
        return None;
    }
    let parts: Vec<_> = path.split_terminator('/').collect();
    if !parts.iter().all(|part| segment(part)) {
        return None;
    }
    Some((url, parts))
}

fn root(url: &Url, base: &[&str]) -> String {
    let mut root = url[..Position::BeforePath].to_owned();
    for part in base {
        root.push('/');
        root.push_str(part);
    }
    root
}

/// Normalizes an HTTP(S) instance root, preserving its case-sensitive base path.
#[must_use]
pub fn instance(value: &str) -> Option<String> {
    let (url, base) = address(value)?;
    Some(root(&url, &base))
}

/// Splits a repository page or HTTP(S) clone URL into its instance root and `owner/name`.
#[must_use]
pub fn repository_url(value: &str) -> Option<(String, String)> {
    let (url, parts) = address(value)?;
    let [base @ .., owner, name] = parts.as_slice() else {
        return None;
    };
    let name = name.strip_suffix(".git").unwrap_or(name);
    if !segment(name) {
        return None;
    }
    Some((root(&url, base), format!("{owner}/{name}")))
}

impl PullPage {
    #[must_use]
    pub fn is_gitea(&self) -> bool {
        is_instance(&self.host)
    }

    /// Reads an HTTP(S) page or one of its tabs. A custom host can run either service.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let page = raw.trim().split(['?', '#']).next()?;
        let (url, parts) = address(page)?;
        let parts = match parts.as_slice() {
            [
                page @ ..,
                "files" | "commits" | "checks" | "changes" | "reviews" | "conflicts",
            ] => page,
            [page @ .., "files" | "commits" | "changes", sha]
                if (7..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                page
            }
            parts => parts,
        };
        let (host, owner, name, number) = match parts {
            [owner, name, "pull", number] => (
                url[Position::BeforeHost..Position::AfterPort].to_owned(),
                owner,
                name,
                number,
            ),
            [base @ .., owner, name, "pulls", number] => (root(&url, base), owner, name, number),
            _ => return None,
        };
        let number = parse_number(number)?;
        let repository = format!("{owner}/{name}");
        Some(Self {
            url: page_url(&host, &repository, number),
            host,
            repository,
            number,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_host_keys_agree_with_chat_and_watch_comparisons() {
        for (left, right, same) in [
            (" GitHub.COM ", "github.com", true),
            ("https://code.test/Team/", "https://code.test/Team", true),
            ("https://code.test/Team", "https://code.test/team", false),
            ("http://code.test/Team", "https://code.test/Team", false),
            ("https://code.test", "code.test", false),
        ] {
            assert_eq!(super::same_host(left, right), same);
            assert_eq!(host_key(left) == host_key(right), same);
        }
    }

    #[test]
    fn a_login_and_clone_url_share_only_the_same_instance_root() {
        for (login, canonical) in [
            ("https://Forge.Test:443", "https://forge.test"),
            ("http://[::1]:80/", "http://[::1]"),
            (
                "http://Forge.Test:3000/Team/Tea/",
                "http://forge.test:3000/Team/Tea",
            ),
        ] {
            assert_eq!(instance(login).as_deref(), Some(canonical));
            for suffix in ["", "/", ".git", ".git/"] {
                let repo = format!("{}/Acme/Kit.io{suffix}", login.trim_end_matches('/'));
                assert_eq!(
                    repository_url(&repo),
                    Some((canonical.to_owned(), "Acme/Kit.io".to_owned()))
                );
            }
        }
        for bad in [
            "https://me:secret@forge.test/a/b",
            "ssh://forge.test/a/b",
            "https://forge.test/a/b?mirror",
            "https://forge.test/a/b#readme",
            "https://forge.test/a/b//",
            "https://forge.test//a/b",
            "https://forge.test/../a/b",
            "https://forge.test/a%2Fb/c",
        ] {
            assert_eq!(instance(bad), None, "{bad}");
            assert_eq!(repository_url(bad), None, "{bad}");
        }
        for bad in [
            "https://forge.test/o",
            "https://forge.test/o/.git",
            "https://forge.test/o/...git",
        ] {
            assert_eq!(repository_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_page_keeps_the_instance_and_the_spelling_of_its_repository() {
        for (raw, host, canonical, gitea) in [
            (
                " https://GitHub.com/Acme/Kit.io/pull/42/files?w=1#r3 ",
                "github.com",
                "https://github.com/Acme/Kit.io/pull/42",
                false,
            ),
            (
                "https://Code.Test:8443/Acme/Kit.io/pull/42/commits/abc1234",
                "code.test:8443",
                "https://code.test:8443/Acme/Kit.io/pull/42",
                false,
            ),
            (
                "https://Forge.Test:3000/Team/Tea/Acme/Kit.io/pulls/42/files?from=%2F#file",
                "https://forge.test:3000/Team/Tea",
                "https://forge.test:3000/Team/Tea/Acme/Kit.io/pulls/42",
                true,
            ),
            (
                "http://[::1]:3000/Acme/Kit.io/pulls/42/",
                "http://[::1]:3000",
                "http://[::1]:3000/Acme/Kit.io/pulls/42",
                true,
            ),
        ] {
            let page = PullPage::parse(raw);
            assert_eq!(page.as_ref().map(PullPage::is_gitea), Some(gitea), "{raw}");
            assert_eq!(
                page,
                Some(PullPage {
                    host: host.into(),
                    repository: "Acme/Kit.io".into(),
                    number: 42,
                    url: canonical.into(),
                })
            );
            assert_eq!(PullPage::parse(canonical), page);
        }
    }

    #[test]
    fn ambiguous_addresses_and_other_pages_do_not_name_a_pull_request() {
        for url in [
            "//forge.test/o/r/pull/1",
            "ssh://forge.test/o/r/pull/1",
            "https:////forge.test/o/r/pull/1",
            "https://me:secret@forge.test/o/r/pulls/1",
            "https://@forge.test/o/r/pull/1",
            "https://forge.test\\mirror.test/o/r/pulls/1",
            "https://forge.test:0/o/r/pull/1",
            "http://127.1/o/r/pulls/1",
            "https://forge..test/o/r/pull/1",
            "https://forge%2etest/o/r/pull/1",
            "https://forge.test/base/../o/r/pulls/1",
            "https://forge.test/base/%2E%2e/o/r/pulls/1",
            "https://forge.test/o%2Fr/name/pull/1",
            "https://forge.test/o/%255cname/pulls/1",
            "https://forge.test/o//r/pulls/1",
            "https://forge.test/o/r/issues/1",
            "https://forge.test/o/r/pull-request/1",
            "https://forge.test/o/r/pulls/1/fake",
            "https://forge.test/o/r/pull/1.patch",
        ] {
            assert_eq!(PullPage::parse(url), None, "{url}");
        }
        for number in [
            "",
            "0",
            "01",
            "+1",
            "-1",
            "3.5",
            "9007199254740992",
            "18446744073709551616",
        ] {
            let url = format!("https://forge.test/o/r/pulls/{number}");
            assert_eq!(PullPage::parse(&url), None, "{url}");
        }
    }
}
