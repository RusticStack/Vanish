//! Queries that name a pull request, a thread's id or a link.

use super::PullRequest;

/// A query that can only mean one pull request.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Named {
    /// "#12", "pr 12" or just "12".
    Number(String),
    /// "owner/repo#12".
    Scoped(String),
    /// Its page, without what differs between two links to it.
    Link(String),
}

impl Named {
    pub fn parse(query: &str) -> Option<Self> {
        let query = query.trim();
        if let Some(number) = number(query) {
            return Some(Self::Number(number.to_owned()));
        }
        if is_scoped(query) && !(is_link(query) && item_page_end(cut_suffix(query)).is_some()) {
            return Some(Self::Scoped(query.to_owned()));
        }
        is_link(query).then(|| Self::Link(canonical(query)))
    }

    pub fn names(&self, pull_request: &PullRequest) -> bool {
        match self {
            Self::Number(number) => {
                let mut buf = [0u8; 20];
                let formatted = super::subject::fmt_u64(pull_request.number, &mut buf);
                *number == formatted
            }
            Self::Scoped(scoped) => {
                let mut buf = String::new();
                pull_request
                    .for_each_reference(&mut buf, |reference| reference.to_lowercase() == *scoped)
            }
            Self::Link(link) => {
                let mut buf = String::new();
                pull_request.for_each_reference(&mut buf, |reference| canonical(reference) == *link)
            }
        }
    }
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|digit| digit.is_ascii_digit())
}

/// The words people write before a pull request's number.
pub(super) fn strip_kind(query: &str) -> &str {
    ["pr", "pull request", "pull"]
        .iter()
        .filter_map(|kind| Some(query.strip_prefix(kind)?.trim_start()))
        .find(|rest| {
            let number = rest.strip_prefix('#').unwrap_or(rest);
            number.starts_with(|c: char| c.is_ascii_digit())
        })
        .unwrap_or(query)
}

fn number(query: &str) -> Option<&str> {
    let kinds = ["pr", "pull request", "pull", ""];
    kinds.iter().find_map(|kind| {
        let rest = query.strip_prefix(kind)?.trim_start();
        let number = rest.strip_prefix('#').unwrap_or(rest).trim_start();
        is_digits(number).then_some(number)
    })
}

fn is_scoped(query: &str) -> bool {
    let is_name = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
    };
    query.rsplit_once('#').is_some_and(|(path, number)| {
        is_digits(number) && path.contains('/') && path.split('/').all(is_name)
    })
}

/// Whether it is an address: with a scheme, or a host with a dot, and a path.
fn is_link(query: &str) -> bool {
    if query.contains(super::text::is_space) {
        return false;
    }
    let (rest, has_scheme) = without_scheme(query);
    rest.split_once('/').is_some_and(|(host, path)| {
        let has_dot = host
            .char_indices()
            .any(|(at, c)| c == '.' && at > 0 && at + 1 < host.len());
        !host.is_empty() && !path.is_empty() && (has_scheme || has_dot)
    })
}

fn without_scheme(link: &str) -> (&str, bool) {
    match link
        .strip_prefix("https://")
        .or_else(|| link.strip_prefix("http://"))
    {
        Some(rest) => (rest, true),
        None => (link, false),
    }
}

/// Without the query and the fragment.
fn cut_suffix(link: &str) -> &str {
    link.find(['?', '#']).map_or(link, |at| &link[..at])
}

/// Where the address of a pull request or issue ends, when a link leads to one or below it.
fn item_page_end(link: &str) -> Option<usize> {
    let is_key = |part: &str| {
        part.rsplit_once('-').is_some_and(|(name, number)| {
            let mut letters = name.bytes();
            is_digits(number)
                && letters.next().is_some_and(|c| c.is_ascii_lowercase())
                && letters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        })
    };
    let mut end = 0;
    let mut previous = None;
    let mut found = None;
    for (at, part) in link.split('/').enumerate() {
        end += part.len() + usize::from(at > 0);
        let is_kind = matches!(
            previous,
            Some("pull" | "pulls" | "pull-requests" | "issue" | "issues" | "merge_requests")
        );
        if is_kind && at > 1 && (is_digits(part) || is_key(part)) {
            found = Some(end);
        }
        previous = Some(part);
    }
    found
}

/// One form for all links to the same page.
fn canonical(link: &str) -> String {
    let lower = link.to_lowercase();
    let bare = cut_suffix(without_scheme(&lower).0).trim_end_matches('/');
    let end = item_page_end(bare).unwrap_or(bare.len());
    bare[..end].to_owned()
}

/// Whether part of an id, a link or `owner/repo#12` is typed. Only with a digit does it count in
/// the middle, and no number is cut in two.
pub(super) fn is_part_of(reference: &str, query: &str) -> bool {
    const SHORTEST: usize = 8;
    if reference.is_empty() || query.encode_utf16().count() < SHORTEST {
        return false;
    }
    let reference = reference.to_lowercase();
    if !query.contains(char::is_numeric) {
        return reference.starts_with(query);
    }
    let is_whole = |rest: &str| !rest.starts_with(char::is_numeric);
    let holds = |text: &str, part: &str| {
        text.find(part)
            .is_some_and(|at| is_whole(&text[at + part.len()..]))
    };
    holds(&reference, query) || query.strip_prefix(reference.as_str()).is_some_and(is_whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_can_name_a_pull_request() {
        let number = |text: &str| Some(Named::Number(text.into()));
        for query in [
            "12",
            "#12",
            "# 12",
            "pr 12",
            "pr#12",
            "pull request #12",
            "pull 12",
        ] {
            assert_eq!(Named::parse(query), number("12"), "{query}");
        }
        assert_eq!(
            Named::parse("owner/repo#12"),
            Some(Named::Scoped("owner/repo#12".into()))
        );
        for query in [
            "https://github.com/owner/repo/pull/12",
            "github.com/owner/repo/pull/12/files?w=1#top",
            "http://github.com/owner/repo/pull/12/",
        ] {
            let link = Named::Link("github.com/owner/repo/pull/12".into());
            assert_eq!(Named::parse(query), Some(link), "{query}");
        }
        for query in ["issue 12", "abc-12", "pr", "12 apples", "fix/login", ""] {
            assert_eq!(Named::parse(query), None, "{query}");
        }
    }

    #[test]
    fn numbers_are_not_cut() {
        assert!(is_part_of("owner/repo#12", "owner/repo#12"));
        assert!(!is_part_of("owner/repo#123", "owner/repo#12"));
        assert!(is_part_of("owner/repository", "owner/re"));
        assert!(!is_part_of("owner/repository", "repository"));
        assert!(!is_part_of("owner/repo#12", "repo#12"));
    }
}
