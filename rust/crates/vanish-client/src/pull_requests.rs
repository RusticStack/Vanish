//! A pull request by its place: the host, the repository and its number.

use vanish_contracts::pull::{PullPage, page_url};
use vanish_contracts::{
    RepositoryIdentity, ThreadPullRequestLink as Link, ThreadPullRequestLinkSource as Source,
};

use crate::ThreadShell;
use crate::adding;

/// Names one pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestPlace {
    pub host: String,
    /// `owner/name`.
    pub repository: String,
    pub number: u64,
}

impl PullRequestPlace {
    /// From the address of its page or of one of the page's tabs.
    #[must_use]
    pub fn at(address: &str) -> Option<Self> {
        let page = PullPage::parse(address)?;
        Some(Self {
            host: page.host,
            repository: page.repository,
            number: page.number,
        })
    }

    #[must_use]
    pub fn address(&self) -> String {
        page_url(&self.host, &self.repository, self.number)
    }

    fn is_of(&self, link: &Link) -> bool {
        // A Gitea host includes its case-sensitive installation path.
        let same_host = if self.host.contains("://") {
            link.host == self.host
        } else {
            link.host.eq_ignore_ascii_case(&self.host)
        };
        link.number == self.number
            && same_host
            && link.repository.eq_ignore_ascii_case(&self.repository)
    }

    /// What the chat keeps of it, when it is linked.
    #[must_use]
    pub fn linked<'a>(&self, chat: &'a ThreadShell) -> Option<&'a Link> {
        let links = chat.pull_requests.as_deref().unwrap_or_default();
        links
            .iter()
            .find(|link| link.source != Source::StackDismissed && self.is_of(link))
    }
}

fn gitea(own: &RepositoryIdentity) -> bool {
    own.provider
        .as_ref()
        .is_some_and(|kind| kind.as_str() == "gitea")
}

/// The pull request in what was typed or pasted; none for anything else. A number alone is one of
/// `own`, the repository of the chat's project.
///
/// # Errors
///
/// When the project cannot resolve a number for the requested provider.
pub fn typed(
    text: &str,
    own: Option<&RepositoryIdentity>,
) -> Result<Option<PullRequestPlace>, &'static str> {
    if let Some(place) = PullRequestPlace::at(text.trim()) {
        return Ok(Some(place));
    }
    let Some(reference) = adding::pull_request(text) else {
        return Ok(None);
    };
    if let Some(place) = PullRequestPlace::at(&reference) {
        return Ok(Some(place));
    }
    let missing = "Paste the full address. This thread has no repository to look the number up in.";
    let own = own.ok_or(missing)?;
    let page = own.web_url.as_deref().ok_or(missing)?;
    if page.contains(['?', '#']) {
        return Err(missing);
    }
    let on_gitea = gitea(own);
    if (on_gitea && text.trim().starts_with("gh pr checkout "))
        || (!on_gitea && text.trim().starts_with("gt pr checkout "))
    {
        return Err("Paste the full address. This command is for a different provider.");
    }
    let route = if on_gitea { "pulls" } else { "pull" };
    PullRequestPlace::at(&format!(
        "{}/{route}/{reference}",
        page.trim_end_matches('/')
    ))
    .map(Some)
    .ok_or(missing)
}

/// The commit an address shows, when it is one of `own`.
#[must_use]
pub fn own_commit(address: &str, own: &RepositoryIdentity) -> Option<String> {
    let page = own.web_url.as_deref()?.trim_end_matches('/');
    let rest = address
        .get(..page.len())
        .filter(|start| {
            if gitea(own) {
                *start == page
            } else {
                start.eq_ignore_ascii_case(page)
            }
        })
        .and_then(|_| address[page.len()..].strip_prefix("/commit/"))?;
    let sha = rest.split(['?', '#', '/']).next()?;
    let is_sha = (7..=40).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit());
    is_sha.then(|| sha.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_belongs_to_the_projects_exact_gitea_instance() -> serde_json::Result<()> {
        let root = "https://forge.test:3000/Tea";
        let own: RepositoryIdentity = serde_json::from_value(serde_json::json!({
            "canonicalKey": "forge.test:3000/Tea/Acme/Harbor",
            "locator": { "source": "git-remote", "remoteName": "origin", "remoteUrl": "git@ssh.test:Acme/Harbor.git" },
            "webUrl": format!("{root}/Acme/Harbor/"),
            "provider": "gitea",
        }))?;
        let place = PullRequestPlace {
            host: root.to_owned(),
            repository: "Acme/Harbor".to_owned(),
            number: 42,
        };
        assert_eq!(place.address(), format!("{root}/Acme/Harbor/pulls/42"));
        for input in ["42", "#42", "gt pr checkout 42"] {
            assert_eq!(typed(input, Some(&own)), Ok(Some(place.clone())));
        }
        assert!(typed("gh pr checkout 42", Some(&own)).is_err());
        assert_eq!(PullRequestPlace::at(&place.address()), Some(place.clone()));
        let mut link: Link = serde_json::from_value(serde_json::json!({
            "host": root, "repository": "Acme/Harbor", "number": 42, "url": place.address(),
            "source": "manual", "linkedAt": "2026-01-01T00:00:00Z", "snapshot": null, "stack": null
        }))?;
        assert!(place.is_of(&link));
        link.host = "https://forge.test:3000/tea".to_owned();
        assert!(!place.is_of(&link));
        assert_eq!(
            own_commit(&format!("{}/Acme/Harbor/commit/abc1234", link.host), &own),
            None
        );
        Ok(())
    }

    #[test]
    fn a_pull_request_is_known_by_its_page_or_its_number() {
        let place = PullRequestPlace {
            host: "github.com".to_owned(),
            repository: "acme/harbor".to_owned(),
            number: 42,
        };
        let page = "https://github.com/acme/harbor/pull/42";
        assert_eq!(place.address(), page);
        assert_eq!(PullRequestPlace::at(page), Some(place.clone()));
        assert_eq!(
            typed(&format!(" {page}/files#r1 "), None),
            Ok(Some(place.clone()))
        );
        assert_eq!(typed("see #42", None), Ok(None));
        assert_eq!(
            PullRequestPlace::at("https://github.com/acme/harbor/issues/42"),
            None
        );
        assert!(typed("#42", None).is_err());

        let own = serde_json::json!({
            "canonicalKey": "github.com/acme/harbor",
            "locator": { "source": "git-remote", "remoteName": "origin", "remoteUrl": "git@github.com:acme/harbor.git" },
            "webUrl": "https://github.com/acme/harbor",
        });
        let own = serde_json::from_value(own).unwrap();
        assert_eq!(typed("#42", Some(&own)), Ok(Some(place)));

        let commit = |address: &str| own_commit(address, &own);
        assert_eq!(
            commit("https://github.com/Acme/Harbor/commit/3f9c2ab#diff-1").as_deref(),
            Some("3f9c2ab")
        );
        assert_eq!(commit("https://github.com/acme/harbor/commit/main"), None);
        assert_eq!(commit("https://github.com/acme/other/commit/3f9c2ab"), None);
    }
}
