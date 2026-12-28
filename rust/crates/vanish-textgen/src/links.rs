//! What the pull requests and issues linked in a message are about, so that a title can name
//! the subject instead of a number.

use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::json;
use url::Url;
use vanish_git::text::utf16_floor;
use vanish_github::Providers;
use vanish_github::pull::PullRef;

const MAX_LINKS: usize = 2;
const TITLE_LIMIT: usize = 300;
const BODY_LIMIT: usize = 1_200;
const TIMEOUT: Duration = Duration::from_secs(3);

/// A message cannot authorize a host. Gitea links still need an exact match
/// in gt's active instances before a read.
fn subject_of(link: &str) -> Option<(Url, PullRef)> {
    static SUBJECT: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"^/([\w.-]+/[\w.-]+)/(?:pull|issues)/([1-9][0-9]*)(?:/.*)?$").ok()
    });
    let mut url = Url::parse(link).ok()?;
    url.set_fragment(None);
    url.set_query(None);
    if let Some(reference) = PullRef::from_url(link)
        && reference.is_gitea()
    {
        return Some((url, reference));
    }
    let plain = url.host_str() == Some("github.com")
        && url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    let found = SUBJECT.as_ref()?.captures(url.path()).filter(|_| plain)?;
    let reference = PullRef::new("github.com", &found[1], found[2].parse().ok()?);
    drop(found);
    Some((url, reference))
}

/// The links in a message to something with a title, each once.
fn links(message: &str) -> Vec<(Url, PullRef)> {
    static LINK: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s<>|"')\]`]+"#).ok());
    let mut found: Vec<(Url, PullRef)> = Vec::new();
    for link in LINK
        .as_ref()
        .into_iter()
        .flat_map(|re| re.find_iter(message))
    {
        // Chinese and similar text runs on after a link without a space.
        let link = link.as_str();
        let link = &link[..link
            .find(|c: char| !c.is_ascii_graphic())
            .unwrap_or(link.len())];
        let link = link.trim_end_matches(['.', ',', ':', ';', '!', '?', '*']);
        if let Some(subject) = subject_of(link)
            && !found.iter().any(|(url, _)| *url == subject.0)
        {
            found.push(subject);
            if found.len() == MAX_LINKS {
                break;
            }
        }
    }
    found
}

/// Only github.com and signed-in Gitea instances may answer.
pub(crate) async fn context(providers: &Providers, message: &str) -> Option<String> {
    let mut links = links(message).into_iter();
    let read = async |link: Option<(Url, PullRef)>| {
        let (url, reference) = link?;
        let read = tokio::time::timeout(TIMEOUT, providers.subject(&reference)).await;
        Some(match read {
            Ok(Ok((title, body))) => format!(
                "{url}\n{}",
                json!({
                    "title": &title[..utf16_floor(&title, TITLE_LIMIT)],
                    "body": &body[..utf16_floor(&body, BODY_LIMIT)],
                })
            ),
            _ => format!("{url}: unavailable"),
        })
    };
    let (first, second) = tokio::join!(read(links.next()), read(links.next()));
    let found: Vec<String> = first.into_iter().chain(second).collect();
    (!found.is_empty()).then(|| found.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_cannot_choose_arbitrary_github_hosts() {
        let found = |message: &str| -> Vec<String> {
            links(message)
                .iter()
                .map(|(url, at)| format!("{url} {}#{}", at.repository, at.number))
                .collect()
        };
        assert_eq!(
            found(
                "see (https://github.com/o/r/pull/12/files#diff), HTTPS://GitHub.com/o/r/issues/3. \
                 and https://github.com/o/r/pull/9"
            ),
            [
                "https://github.com/o/r/pull/12/files o/r#12",
                "https://github.com/o/r/issues/3 o/r#3"
            ]
        );
        assert_eq!(
            found("请看https://github.com/o/r/pull/12。谢谢"),
            ["https://github.com/o/r/pull/12 o/r#12"]
        );
        let gitea = links("https://git.lan:3080/Code/o/r/pulls/42#comment-1");
        assert_eq!(gitea[0].1.host, "https://git.lan:3080/Code");
        for other in [
            "https://github.com/o/r",
            "https://github.attacker.test/o/r/issues/42",
            "https://user@github.com/o/r/pull/1",
            "https://github.com:8443/o/r/pull/1",
            "http://github.com/o/r/pull/1",
        ] {
            assert!(found(other).is_empty(), "{other}");
        }
    }
}
