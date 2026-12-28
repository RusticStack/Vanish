//! What the pull requests and issues linked in a message are about, so that a title can name
//! the subject instead of a number.

use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::json;
use url::Url;
use vanish_contracts::pull::{PullPage, parse_number, repository_url};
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
    let path = link.split(['?', '#']).next()?;
    if !["/pull/", "/pulls/", "/issues/"]
        .into_iter()
        .any(|route| path.contains(route))
    {
        return None;
    }
    let url = Url::parse(path).ok()?;
    let reference = if let Some(page) = PullPage::parse(path) {
        let github = url.scheme() == "https" && page.host == "github.com";
        if !github && !page.is_gitea() {
            return None;
        }
        PullRef::new(page.host, page.repository, page.number)
    } else {
        let (repo, number) = path.rsplit_once("/issues/")?;
        if repo.ends_with('/') || repo.ends_with(".git") {
            return None;
        }
        let number = parse_number(number.strip_suffix('/').unwrap_or(number))?;
        let (root, repository) = repository_url(repo)?;
        let host = if root == "https://github.com" {
            "github.com".to_owned()
        } else {
            root
        };
        PullRef::new(host, repository, number)
    };
    if (reference.is_gitea() && url.host_str() == Some("github.com"))
        || reference
            .repository
            .split('/')
            .any(|part| part.starts_with('-'))
    {
        return None;
    }
    Some((url, reference))
}

/// Only authorized links count towards the two previews. gt looks up local accounts.
async fn links<F: Future<Output = bool>>(
    message: &str,
    signed_in: impl Fn(String) -> F,
) -> Vec<(Url, PullRef)> {
    static LINK: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s<>|"')`]+"#).ok());
    let mut found: Vec<(Url, PullRef)> = Vec::new();
    for link in LINK
        .as_ref()
        .into_iter()
        .flat_map(|re| re.find_iter(message))
    {
        if message[..link.start()]
            .ends_with(|c: char| c.is_ascii_alphanumeric() || "+.@:/-_".contains(c))
        {
            continue;
        }
        // Chinese and similar text runs on after a link without a space.
        let link = link.as_str();
        let link = &link[..link
            .find(|c: char| !c.is_ascii_graphic())
            .unwrap_or(link.len())];
        let link = link.trim_end_matches(['.', ',', ':', ';', '!', '?', '*', ']']);
        if let Some((url, reference)) = subject_of(link)
            && !found.iter().any(|(_, at)| at == &reference)
            && (!reference.is_gitea() || signed_in(reference.host.clone()).await)
        {
            found.push((url, reference));
            if found.len() == MAX_LINKS {
                break;
            }
        }
    }
    found
}

/// Only github.com and signed-in Gitea instances may answer.
pub(crate) async fn context(providers: &Providers, message: &str) -> Option<String> {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let mut links = links(message, |host| async move {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::timeout_at(deadline, providers.gitea_signed_in(&host))
            .await
            .unwrap_or(false)
    })
    .await
    .into_iter();
    let read = async |link: Option<(Url, PullRef)>| {
        let (url, reference) = link?;
        let read = tokio::time::timeout_at(deadline, providers.subject(&reference)).await;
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

    async fn found(message: &str) -> Vec<String> {
        links(message, |host| {
            std::future::ready(host == "https://git.lan:3080/Code")
        })
        .await
        .iter()
        .map(|(url, at)| format!("{url} {}#{}", at.repository, at.number))
        .collect()
    }

    #[tokio::test]
    async fn links_cannot_choose_arbitrary_github_hosts() {
        assert_eq!(
            found(
                "see (https://github.com/o/r/pull/12/files#diff), HTTPS://GitHub.com/o/r/issues/3. \
                 and https://github.com/o/r/pull/9"
            )
            .await,
            [
                "https://github.com/o/r/pull/12/files o/r#12",
                "https://github.com/o/r/issues/3 o/r#3"
            ]
        );
        assert_eq!(
            found("请看https://github.com/o/r/pull/12。谢谢").await,
            ["https://github.com/o/r/pull/12 o/r#12"]
        );
        for other in [
            "https://github.com/o/r",
            "https://github.attacker.test/o/r/issues/42",
            "https://user@github.com/o/r/pull/1",
            "https://github.com:8443/o/r/pull/1",
            "http://github.com/o/r/pull/1",
            "https://github.com/a/../o/r/issues/1",
            "https://@github.com/o/r/issues/42",
            "https://github.com/o/r/issues/0",
            "https://github.com/o/r/pull/1.patch",
            "javascript:https://github.com/o/r/pull/1",
        ] {
            assert!(found(other).await.is_empty(), "{other}");
        }
    }

    #[tokio::test]
    async fn malformed_requests_cannot_select_an_account() {
        let checks = std::cell::Cell::new(0);
        let found = links(
            "https://git.lan:3080/Code/../Code/o/r/pulls/3 https://git.lan:3080/Code/o/r//issues/4 \
             https://user@git.lan:3080/Code/o/r/issues/1 https://example.test/https://github.com/o/r/pull/3 \
             http://github.com/o/r/issues/1 https://github.com/o/r/pulls/2 https://github.com/o/r/issues/3",
            |_| {
                checks.set(checks.get() + 1);
                std::future::ready(true)
            },
        ).await;
        assert_eq!(checks.get(), 0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, PullRef::new("github.com", "o/r", 3));
    }

    #[tokio::test]
    async fn only_the_signed_in_instance_supplies_pr_and_issue_previews() {
        let root = "https://git.lan:3080/Code";
        let message = format!(
            "https://git.lan:3080/code/o/r/pulls/1 http://git.lan:3080/Code/o/r/issues/2 \
             https://git.lan/Code/o/r/issues/3 https://git.lan:3080/o/r/pulls/4 \
             {root}/Acme/R/pulls/42#comment-1 {root}/Acme/R/pulls/42/files \
             {root}/Acme/R/issues/7?from=elsewhere"
        );
        assert_eq!(
            found(&message).await,
            [
                format!("{root}/Acme/R/pulls/42 Acme/R#42"),
                format!("{root}/Acme/R/issues/7 Acme/R#7"),
            ]
        );
    }

    #[tokio::test]
    async fn rejected_hosts_and_malformed_links_leave_both_slots_free() {
        let message = "https://github.attacker.test/o/r/issues/4 https://unknown.test/o/r/pulls/5 \
            https://git.lan:3080/Code%2Fo/r/pulls/6 https://github.com/o/r/issues/+3 \
            https://github.com/o/r/pull/1 https://github.com/o/r/issues/2";
        assert_eq!(
            found(message).await,
            [
                "https://github.com/o/r/pull/1 o/r#1",
                "https://github.com/o/r/issues/2 o/r#2",
            ]
        );
    }
}
