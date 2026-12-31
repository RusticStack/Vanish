//! Which repository a checkout, a selector or a pull request reference names.

use serde::{Deserialize, Serialize};
use vanish_git::remote_url::normalize_git_remote_url;

pub use vanish_contracts::pull::{host_key, is_instance as is_gitea};

/// One repository on one instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locator {
    pub host: String,
    pub owner: String,
    pub name: String,
}

impl Locator {
    #[must_use]
    pub fn name_with_owner(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

/// `owner/name` with each part encoded for a path.
pub(crate) fn encode_path(repository: &str) -> String {
    repository
        .split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn encode_segment(value: &str) -> String {
    const KEPT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    percent_encoding::utf8_percent_encode(value, KEPT).to_string()
}

/// The name and URL of every fetch remote `git remote -v` prints.
#[must_use]
pub fn parse_fetch_remotes(remotes: &str) -> Vec<(&str, &str)> {
    remotes
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (name, url, direction) = (parts.next()?, parts.next()?, parts.next()?);
            // Partial clones append the promisor filter, e.g. `(fetch) [blob:none]`.
            let filter = parts.collect::<Vec<_>>().join(" ");
            (direction == "(fetch)"
                && (filter.is_empty() || (filter.starts_with('[') && filter.ends_with(']'))))
            .then_some((name, url))
        })
        .collect()
}

#[must_use]
pub fn is_ssh_url(url: &str) -> bool {
    let url = url.trim();
    if url.to_ascii_lowercase().starts_with("ssh://") {
        return true;
    }
    // The scp form, `[user@]host:path`. One letter before the colon is a Windows drive.
    !url.contains("://")
        && url.split_once(':').is_some_and(|(host, _)| {
            host.len() > 1 && !host.contains(['/', '\\']) && !host.ends_with(' ')
        })
}

pub use vanish_git::homes::is_github_host;

/// `Some(None)` is an alias that is not GitHub; `None` is not an alias.
fn ssh_alias(host: &str) -> Option<Option<&'static str>> {
    if !host.contains('.') {
        return Some(host.contains("github").then_some("github.com"));
    }
    is_dot_com_alias(host).then_some(Some("github.com"))
}

fn is_dot_com_alias(host: &str) -> bool {
    host.strip_prefix("github.com-").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    })
}

/// `host/path` of a remote URL, lower-cased.
fn remote_parts(url: &str) -> Vec<String> {
    normalize_git_remote_url(url)
        .split('/')
        .map(str::to_owned)
        .collect()
}

fn first_part(url: &str) -> String {
    remote_parts(url).into_iter().next().unwrap_or_default()
}

/// The API host of a remote URL, when it is GitHub.
#[must_use]
pub fn api_host_for_remote(url: &str) -> Option<String> {
    let host = first_part(url);
    if is_ssh_url(url)
        && let Some(aliased) = ssh_alias(&host)
    {
        return aliased.map(str::to_owned);
    }
    is_github_host(&host).then_some(host)
}

/// Cleanup cannot rely on gh's SSH alias guesses, a default repository or a mirror.
#[must_use]
pub fn github_primary(remote: &str) -> Option<Locator> {
    let remote = vanish_git::homes::display_url(remote)?;
    let url = url::Url::parse(&remote).ok()?;
    let host = vanish_git::homes::host(&remote)?;
    if !matches!(url.scheme(), "https" | "http" | "ssh" | "git")
        || !host.contains('.')
        || host.contains(':')
        || api_host_for_remote(&remote)? != host
    {
        return None;
    }
    let page = format!("https://{host}{}", url.path());
    let (root, slug) = vanish_contracts::pull::repository_url(&page)?;
    if root != format!("https://{host}") {
        return None;
    }
    let (owner, name) = slug.split_once('/')?;
    Some(locator(&host, owner, name))
}

fn api_host_for_hint(hint: &str, remotes: &[(&str, &str)]) -> String {
    let hint = hint.to_ascii_lowercase();
    if is_dot_com_alias(&hint) {
        let matching: Vec<_> = remotes
            .iter()
            .filter(|(_, url)| first_part(url) == hint)
            .collect();
        if matching.is_empty() || matching.iter().any(|(_, url)| !is_ssh_url(url)) {
            return hint;
        }
    }
    ssh_alias(&hint).flatten().map_or(hint, str::to_owned)
}

fn locator(host: &str, owner: &str, name: &str) -> Locator {
    Locator {
        host: host.to_owned(),
        owner: owner.to_owned(),
        name: name.to_owned(),
    }
}

/// gh's choice among the remotes, led by the one `gh repo set-default` marked.
fn base_repository(remotes: &[(&str, &str)], resolved: &str, host: &str) -> Option<Locator> {
    let mut repositories: Vec<(&str, Locator)> = Vec::new();
    for (remote, url) in remotes {
        let parts = remote_parts(url);
        let [remote_host, owner, name] = parts.as_slice() else {
            return None;
        };
        let remote_host = match (is_ssh_url(url), ssh_alias(remote_host)) {
            (true, Some(Some(aliased))) => aliased,
            _ => remote_host,
        };
        if remote_host != host || owner.is_empty() || name.is_empty() {
            return None;
        }
        repositories.retain(|(known, _)| known != remote);
        repositories.push((remote, locator(host, owner, name)));
    }
    let find = |remote: &str| {
        repositories
            .iter()
            .find(|(name, _)| *name == remote)
            .map(|(_, locator)| locator.clone())
    };
    let marks: Vec<(&str, &str)> = resolved
        .lines()
        .filter_map(|line| {
            let (key, value) = line.trim().split_once(char::is_whitespace)?;
            let remote = key.strip_prefix("remote.")?.strip_suffix(".gh-resolved")?;
            find(remote).map(|_| (remote, value.trim()))
        })
        .collect();
    match marks.as_slice() {
        [] => {}
        [(remote, "base")] => return find(remote),
        [(_, mark)] => {
            let mark = mark.to_lowercase();
            return match mark.split('/').collect::<Vec<_>>().as_slice() {
                [owner, name] if !owner.is_empty() && !name.is_empty() => {
                    Some(locator(host, owner, name))
                }
                _ => None,
            };
        }
        _ => return None,
    }
    let score = |remote: &str| {
        ["origin", "github", "upstream"]
            .iter()
            .position(|known| known.eq_ignore_ascii_case(remote))
            .map_or(0, |index| index + 1)
    };
    repositories.sort_by_key(|(remote, _)| std::cmp::Reverse(score(remote)));
    let mut ranked = repositories.into_iter();
    let (top, repository) = ranked.next()?;
    ranked
        .next()
        .is_none_or(|(next, _)| score(top) > score(next))
        .then_some(repository)
}

/// The repository a checkout's pull requests belong to, and the host looked on.
#[must_use]
pub fn resolve_repository(
    remotes: &str,
    resolved: &str,
    host_hint: Option<&str>,
    default_host: &str,
) -> (String, Option<Locator>) {
    let remotes = parse_fetch_remotes(remotes);
    let hosts: Vec<Option<String>> = remotes
        .iter()
        .map(|(_, url)| api_host_for_remote(url))
        .collect();
    let host = host_hint
        .map(|hint| api_host_for_hint(hint, &remotes))
        .or_else(|| {
            remotes
                .iter()
                .zip(&hosts)
                .find(|((name, _), host)| *name == "origin" && host.is_some())
                .and_then(|(_, host)| host.clone())
        })
        .or_else(|| hosts.iter().flatten().next().cloned())
        .unwrap_or_else(|| default_host.to_owned());
    if let Some(found) = base_repository(&remotes, resolved, &host) {
        return (host, Some(found));
    }
    let rank = |name: &str| {
        ["upstream", "github", "origin"]
            .iter()
            .position(|known| known.eq_ignore_ascii_case(name))
            .unwrap_or(99)
    };
    let mut candidates: Vec<(&str, &str)> = remotes
        .iter()
        .zip(&hosts)
        .filter(|((_, url), remote_host)| match remote_host {
            Some(remote_host) => *remote_host == host,
            None => first_part(url) == host,
        })
        .map(|(remote, _)| *remote)
        .collect();
    candidates.sort_by_key(|(name, _)| rank(name));
    let found = candidates
        .iter()
        .find_map(|(_, url)| match remote_parts(url).as_slice() {
            [_, owner, name] if !owner.is_empty() && !name.is_empty() => {
                Some(locator(&host, owner, name))
            }
            _ => None,
        });
    (host, found)
}

fn without_git_suffix(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.len().checked_sub(4) {
        Some(at) if trimmed.is_char_boundary(at) && trimmed[at..].eq_ignore_ascii_case(".git") => {
            &trimmed[..at]
        }
        _ => path,
    }
}

/// The host and path of an `http(s)` URL.
pub(crate) fn web_url(value: &str) -> Option<(String, String)> {
    let lower = value.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return None;
    }
    let url = url::Url::parse(value).ok()?;
    let mut host = url.host_str()?.to_ascii_lowercase();
    if let Some(port) = url.port() {
        host = format!("{host}:{port}");
    }
    Some((host, url.path().to_owned()))
}

/// Reads `owner/name`, `host/owner/name` or a repository URL.
#[must_use]
pub fn parse_selector(selector: &str, default_host: &str) -> Option<Locator> {
    let trimmed = selector.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let (host, path) = web_url(trimmed)?;
        let parts: Vec<&str> = without_git_suffix(&path)
            .split('/')
            .filter(|p| !p.is_empty())
            .collect();
        return match parts.as_slice() {
            [owner, name] => Some(locator(&host, owner, name)),
            _ => None,
        };
    }
    let parts: Vec<&str> = without_git_suffix(trimmed)
        .split('/')
        .filter(|p| !p.is_empty())
        .collect();
    match parts.as_slice() {
        [owner, name] => Some(locator(default_host, owner, name)),
        [host, owner, name] if is_github_host(host) => {
            Some(locator(&host.to_ascii_lowercase(), owner, name))
        }
        _ => None,
    }
}

/// What a person typed to name a pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reference {
    Number(u64),
    Url(Locator, u64),
    Branch(String),
}

#[must_use]
pub fn parse_reference(reference: &str) -> Reference {
    let trimmed = reference.trim();
    let number = |text: &str| {
        (!text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse::<u64>().ok())
            .flatten()
    };
    if let Some(number) = number(trimmed.strip_prefix('#').unwrap_or(trimmed)) {
        return Reference::Number(number);
    }
    if let Some(page) = vanish_contracts::pull::PullPage::parse(trimmed)
        && let Some((owner, name)) = page.repository.split_once('/')
    {
        return Reference::Url(locator(&page.host, owner, name), page.number);
    }
    Reference::Branch(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_base_repository_like_gh() {
        let remotes = "fork\tgit@github.com:Me/App.git (fetch)\n\
                       origin\thttps://github.com/Acme/App (fetch) [blob:none]\n\
                       origin\thttps://github.com/Acme/App (push)\n";
        let found = |resolved| resolve_repository(remotes, resolved, None, "github.com").1;
        assert_eq!(
            found("").map(|l| l.name_with_owner()),
            Some("acme/app".into())
        );
        assert_eq!(
            found("remote.fork.gh-resolved base").map(|l| l.name_with_owner()),
            Some("me/app".into())
        );
        assert_eq!(
            found("remote.origin.gh-resolved Other/Thing").map(|l| l.name_with_owner()),
            Some("other/thing".into())
        );
    }

    #[test]
    fn cleanup_requires_the_remote_itself_to_name_the_github_repository() {
        for remote in [
            "git@github.com:o/r.git",
            "https://github.com/o/r",
            "ssh://github.com:22/o/r.git",
        ] {
            assert_eq!(
                github_primary(remote),
                Some(locator("github.com", "o", "r"))
            );
        }
        for remote in [
            "git@github-work:o/r.git",
            "ssh://github.com-work/o/r.git",
            "ssh://github.com:2222/o/r.git",
            "https://github.com:3080/o/r",
            "https://github.com/Team/o/r",
        ] {
            assert_eq!(github_primary(remote), None, "{remote}");
        }
    }

    #[test]
    fn reads_selectors_and_references() {
        assert_eq!(
            api_host_for_remote("git@github-work:o/r.git"),
            Some("github.com".into())
        );
        assert_eq!(api_host_for_remote("git@gitlab.com:o/r.git"), None);
        assert_eq!(
            parse_selector("https://github.com/o/r.git", "github.com"),
            Some(locator("github.com", "o", "r"))
        );
        assert_eq!(parse_selector("example.com/o/r", "github.com"), None);
        assert_eq!(parse_reference("#12"), Reference::Number(12));
        assert_eq!(
            parse_reference("https://github.com/o/r/pull/7/files"),
            Reference::Url(locator("github.com", "o", "r"), 7)
        );
        assert_eq!(
            parse_reference("feature/x"),
            Reference::Branch("feature/x".into())
        );
    }
}
