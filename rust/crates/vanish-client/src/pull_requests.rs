//! A pull request by its place: the host, the repository and its number.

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
        let page = address
            .strip_prefix("https://")
            .or_else(|| address.strip_prefix("http://"))?;
        let mut parts = page.split(['?', '#']).next()?.split('/');
        let (host, owner, name) = (parts.next()?, parts.next()?, parts.next()?);
        let is_pull = parts.next() == Some("pull");
        let number = parts.next()?.parse().ok().filter(|number| *number > 0)?;
        (is_pull && ![host, owner, name].contains(&"")).then(|| Self {
            host: host.to_owned(),
            repository: format!("{owner}/{name}"),
            number,
        })
    }

    /// The address of its page.
    #[must_use]
    pub fn address(&self) -> String {
        format!(
            "https://{}/{}/pull/{}",
            self.host, self.repository, self.number
        )
    }

    fn is_of(&self, link: &Link) -> bool {
        link.number == self.number
            && link.host.eq_ignore_ascii_case(&self.host)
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

/// The pull request in what was typed or pasted; none for anything else. A number alone is one of
/// `own`, the repository of the chat's project.
///
/// # Errors
///
/// When a number is typed and the project has no page on the web.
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
    let page = own.and_then(|own| own.web_url.as_deref());
    page.and_then(|page| {
        PullRequestPlace::at(&format!("{}/pull/{reference}", page.trim_end_matches('/')))
    })
    .map(Some)
    .ok_or(
        "Paste the full address. This thread has no repository on GitHub to look the number up in.",
    )
}

/// The commit an address shows, when it is one of `own`.
#[must_use]
pub fn own_commit(address: &str, own: &RepositoryIdentity) -> Option<String> {
    let page = own.web_url.as_deref()?.trim_end_matches('/');
    let rest = address
        .get(..page.len())
        .filter(|start| start.eq_ignore_ascii_case(page))
        .and_then(|_| address[page.len()..].strip_prefix("/commit/"))?;
    let sha = rest.split(['?', '#', '/']).next()?;
    let is_sha = (7..=40).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit());
    is_sha.then(|| sha.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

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
