//! Links that open a chat with a text to look over: `vanish://new?prompt=…`. Anyone can write one,
//! so what a link carries is only put into the message field, never sent, and characters that a
//! reader cannot see are taken out.

use std::cmp::Reverse;
use std::sync::Arc;

use url::form_urlencoded;
use vanish_contracts::pull::{PullPage, page_url, parse_number, repository_url};
use vanish_contracts::{
    ServerProvider, ServerProviderAvailability as Availability, ServerProviderState as State,
};

use crate::composer::{find_model, without_context_links};
use crate::contracts::pull::chains::key as pull_key;
use crate::sidebar::is_about;
use crate::snapshot::ServerSnapshot;
use crate::{Id, ProjectShell, ServerConfig, ServerKey, ThreadShell};

/// UTF-16 units of the text in a link.
const MAX_PROMPT: usize = 8_000;
const GITHUB: &str = "github.com";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PromptLinkError {
    #[error("Its prompt is longer than 8,000 characters.")]
    TooLong,
    #[error("Its prompt had only hidden characters, so it may be malicious.")]
    OnlyHidden,
    #[error("It has no prompt.")]
    NoPrompt,
    #[error("It names a repository Vanish cannot read.")]
    Repository,
    #[error("It names a pull request Vanish cannot read.")]
    PullRequest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedPrompt {
    pub text: String,
    /// How many characters nobody could have seen were taken out.
    pub hidden: usize,
}

/// A repository by its page, on whatever host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedRepository {
    /// GitHub host or instance URL, including any case-sensitive installation path.
    host: String,
    /// `owner/name` as it was written.
    path: String,
}

/// What a link to a new chat asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptLink {
    /// None only beside a pull request.
    pub prompt: Option<LinkedPrompt>,
    pub repository: Option<LinkedRepository>,
    /// A pull request of the repository.
    pub pull_request: Option<u64>,
    pub provider: Option<String>,
    pub model: Option<String>,
}

/// The account and model a link means on one server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedModel {
    pub instance: String,
    pub model: String,
    /// False when no account of the provider has the model and the usual one stands in.
    pub exact: bool,
}

impl LinkedRepository {
    /// From `owner/name` on GitHub or the address of a repository.
    fn read(written: &str) -> Option<Self> {
        let written = written.trim();
        let short;
        let address = if written.contains("://") {
            written
        } else {
            if written.split('/').count() != 2 {
                return None;
            }
            short = format!("https://{GITHUB}/{written}");
            &short
        };
        let (root, path) = repository_url(address)?;
        if path
            .split('/')
            .any(|part| part.len() > 100 || part.trim_matches('.').is_empty())
        {
            return None;
        }
        let host = if root == "https://github.com" {
            GITHUB.to_owned()
        } else {
            root
        };
        Some(Self { host, path })
    }

    /// What to call it: with its host, unless that is GitHub.
    #[must_use]
    pub fn name(&self) -> String {
        if self.host == GITHUB {
            self.path.clone()
        } else {
            format!("{}/{}", self.site(), self.path)
        }
    }

    fn site(&self) -> &str {
        self.host.strip_prefix("https://").unwrap_or(&self.host)
    }

    /// Its page, which also clones it.
    #[must_use]
    pub fn url(&self) -> String {
        if self.host.contains("://") {
            format!("{}/{}", self.host, self.path)
        } else {
            format!("https://{}/{}", self.host, self.path)
        }
    }

    #[must_use]
    pub fn pull_request_url(&self, number: u64) -> String {
        page_url(&self.host, &self.path, number)
    }

    fn from_remote(key: &str, remote: Option<&str>) -> Option<Self> {
        if let Some(web) = remote.filter(|r| r.starts_with("https://") || r.starts_with("http://"))
        {
            return Self::read(web);
        }
        if key.contains("://") {
            Self::read(key)
        } else {
            Self::read(&format!("https://{key}"))
        }
    }

    fn is_of(&self, project: &ProjectShell) -> bool {
        let same = |other: Self| {
            self.site() == other.site() && self.path.eq_ignore_ascii_case(&other.path)
        };
        if Self::of_project(project).is_some_and(same) {
            return true;
        }
        let origin = project
            .repository_identity
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|identity| identity.origin.as_ref());
        origin
            .and_then(|origin| {
                Self::from_remote(&origin.canonical_key, origin.remote_url.as_deref())
            })
            .is_some_and(same)
    }

    /// The repository of a project, for a link to it.
    #[must_use]
    pub fn of_project(project: &ProjectShell) -> Option<Self> {
        let identity = project.repository_identity.as_ref()?.as_ref()?;
        if let Some(web) = identity.web_url.as_deref() {
            return Self::read(web);
        }
        Self::from_remote(&identity.canonical_key, Some(&identity.locator.remote_url))
    }
}

/// `owner/name/123`, `owner/name#123` or a pull request page.
fn read_pull_request(written: &str) -> Option<(LinkedRepository, u64)> {
    let written = written.trim();
    if written.contains("://") {
        let page = PullPage::parse(written)?;
        let github = written.starts_with("https://") && page.host.contains('.');
        if !page.is_gitea() && !github {
            return None;
        }
        return Some((
            LinkedRepository {
                host: page.host,
                path: page.repository,
            },
            page.number,
        ));
    }
    let path = written.split('?').next()?;
    let (repository, number) = match path.split_once("/pull/") {
        Some((repository, rest)) => (repository, rest.split(['/', '#']).next()?),
        None => path.rsplit_once(['/', '#'])?,
    };
    Some((LinkedRepository::read(repository)?, parse_number(number)?))
}

/// A character that a reader does not see but a model reads.
fn is_hidden(character: char) -> bool {
    matches!(u32::from(character),
        0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F | 0x7F..=0x9F | 0xAD | 0x034F | 0x061C
        | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x200B | 0x200C | 0x200E | 0x200F
        | 0x202A..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0D | 0xFEFF | 0xFFA0
        | 0xFFF0..=0xFFFB | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

fn joins_emoji(character: Option<&char>) -> bool {
    character.is_some_and(
        |character| matches!(u32::from(*character), 0x1F000..=0x1FAFF | 0x2190..=0x2BFF | 0xFE0F),
    )
}

/// The start of a list or of code keeps its indentation; a slash command stands at the very start.
fn trimmed(text: &str) -> &str {
    let text = text.trim_end();
    let body = text.trim_start();
    if !text.contains('\n') || body.starts_with('/') {
        return body;
    }
    let blank = text.len() - body.len();
    let line = text[..blank].rfind('\n').map_or(0, |at| at + 1);
    &text[line..]
}

/// Takes out what nobody can see.
fn sanitize(raw: &str) -> LinkedPrompt {
    let raw = raw
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}'], "\n");
    let mut hidden = 0;
    let seen: Vec<char> = raw
        .chars()
        .filter(|character| {
            let hides = is_hidden(*character);
            hidden += usize::from(hides);
            !hides
        })
        .collect();
    let mut text = String::with_capacity(raw.len());
    for (index, character) in seen.iter().enumerate() {
        // It joins the parts of an emoji, and hides anywhere else.
        let before = index.checked_sub(1).and_then(|index| seen.get(index));
        if *character == '\u{200D}' && !(joins_emoji(before) && joins_emoji(seen.get(index + 1))) {
            hidden += 1;
        } else {
            text.push(*character);
        }
    }
    LinkedPrompt {
        text: trimmed(&text).to_owned(),
        hidden,
    }
}

fn prompt(raw: Option<&str>) -> Result<Option<LinkedPrompt>, PromptLinkError> {
    let Some(raw) = raw else { return Ok(None) };
    if raw.encode_utf16().count() > MAX_PROMPT {
        return Err(PromptLinkError::TooLong);
    }
    let prompt = sanitize(raw);
    match (prompt.text.is_empty(), prompt.hidden) {
        (false, _) => Ok(Some(prompt)),
        (true, 0) => Ok(None),
        (true, _) => Err(PromptLinkError::OnlyHidden),
    }
}

/// The text a link to an existing chat carries, from what follows its `?`.
///
/// # Errors
/// When the text is not one to show.
pub fn read_prompt(query: &str) -> Result<Option<LinkedPrompt>, PromptLinkError> {
    let raw = form_urlencoded::parse(query.as_bytes()).find(|(name, _)| name == "prompt");
    prompt(raw.as_ref().map(|(_, value)| &**value))
}

/// A link to a new chat, from what follows its `?`.
///
/// # Errors
/// When it asks for nothing, or for something that cannot be read.
pub fn read(query: &str) -> Result<PromptLink, PromptLinkError> {
    let of = |wanted: &str| {
        form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == wanted)
            .map(|(_, value)| value.into_owned())
    };
    let word = |wanted: &str| {
        of(wanted)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let prompt = read_prompt(query)?;
    let (repository, pull_request) = match (of("pr"), of("repo")) {
        (Some(written), _) => {
            let (repository, number) =
                read_pull_request(&written).ok_or(PromptLinkError::PullRequest)?;
            (Some(repository), Some(number))
        }
        _ if prompt.is_none() => return Err(PromptLinkError::NoPrompt),
        (None, Some(written)) => {
            let repository = LinkedRepository::read(&written).ok_or(PromptLinkError::Repository)?;
            (Some(repository), None)
        }
        (None, None) => (None, None),
    };
    Ok(PromptLink {
        prompt,
        repository,
        pull_request,
        provider: word("provider").map(|provider| provider.to_lowercase()),
        model: word("model"),
    })
}

/// A link that opens a new chat with `text`. None when the text is too long for one, or empty.
/// `model` is a provider and one of its models.
#[must_use]
pub fn write(
    text: &str,
    repository: Option<&LinkedRepository>,
    model: Option<(&str, &str)>,
) -> Option<String> {
    let text = without_context_links(text, None);
    let text = trimmed(&text);
    if text.encode_utf16().count() > MAX_PROMPT || sanitize(text).text.is_empty() {
        return None;
    }
    let mut query = form_urlencoded::Serializer::new(String::new());
    query.append_pair("prompt", text);
    if let Some(repository) = repository {
        let on_github = repository.host == GITHUB;
        let url = repository.url();
        query.append_pair("repo", if on_github { &repository.path } else { &url });
    }
    if let Some((provider, model)) = model {
        query.append_pair("provider", provider);
        query.append_pair("model", model);
    }
    Some(format!("vanish://new?{}", query.finish()))
}

/// The project of a repository that was worked in last.
#[must_use]
pub fn project_of(
    servers: &[Arc<ServerSnapshot>],
    repository: &LinkedRepository,
) -> Option<(ServerKey, Id)> {
    let projects = servers.iter().flat_map(|server| {
        let of = server.chats.projects.iter();
        of.filter(|(_, project)| repository.is_of(project))
            .map(move |(id, _)| (server, id))
    });
    let (server, id) = projects.max_by_key(|(server, id)| {
        let threads = server.chats.threads.values();
        let last = threads
            .filter(|thread| thread.project_id.as_str() == &***id)
            .map(|thread| thread.updated_at.epoch_millis())
            .max();
        (last, server.this_machine)
    })?;
    Some((server.key.clone(), id.clone()))
}

/// The newest chat about a pull request.
#[must_use]
pub fn chat_of(
    servers: &[Arc<ServerSnapshot>],
    repository: &LinkedRepository,
    number: u64,
) -> Option<(ServerKey, Id)> {
    let key = pull_key(&repository.host, &repository.path, number);
    // A side chat has the pull requests of its parent.
    let stands = |thread: &ThreadShell| {
        thread.archived_at.is_none() && thread.lineage.side_chat != Some(true)
    };
    servers
        .iter()
        .flat_map(|server| server.chats.threads.iter().map(move |chat| (server, chat)))
        .filter(|(_, (_, thread))| stands(thread) && is_about(thread, &key))
        .max_by_key(|(_, (_, thread))| thread.updated_at.epoch_millis())
        .map(|(server, (id, _))| (server.key.clone(), id.clone()))
}

/// The account and model for a provider's name in a link. None when no account of it can be used:
/// what the user usually takes applies then.
#[must_use]
pub fn model(config: &ServerConfig, provider: &str, model: Option<&str>) -> Option<LinkedModel> {
    let driver = if provider == "claude" {
        "claudeagent"
    } else {
        provider
    };
    let mut usable: Vec<&ServerProvider> = config
        .providers
        .iter()
        .filter(|one| {
            one.driver.as_str().eq_ignore_ascii_case(driver)
                && one.enabled
                && one.availability != Some(Availability::Unavailable)
                && matches!(one.status, State::Ready | State::Warning)
        })
        .collect();
    usable.sort_by_key(|one| Reverse(one.status == State::Ready));
    let found = |provider: &ServerProvider, slug: &str, exact| LinkedModel {
        instance: provider.instance_id.as_str().to_owned(),
        model: slug.to_owned(),
        exact,
    };
    let named = model.and_then(|wanted| {
        usable.iter().find_map(|provider| {
            let listed = provider.models.iter().map(|one| (&*one.slug, &*one.name));
            Some(found(provider, find_model(provider, listed, wanted)?, true))
        })
    });
    named.or_else(|| {
        let first = usable.first()?;
        let models = &first.models;
        let usual = models.iter().find(|one| one.is_default == Some(true));
        Some(found(
            first,
            &usual.or(models.first())?.slug,
            model.is_none(),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::sample::{home, with_projects};
    use serde_json::json;

    fn text(query: &str) -> LinkedPrompt {
        read(query).unwrap().prompt.unwrap()
    }

    #[test]
    fn a_link_asks_for_a_prompt_a_place_and_a_model() {
        let link = read("prompt=Fix+the%20build&repo=Owner/name.git&provider=Codex&model=gpt-5.5")
            .unwrap();
        assert_eq!(link.prompt.unwrap().text, "Fix the build");
        assert_eq!(
            link.repository.unwrap().url(),
            "https://github.com/Owner/name"
        );
        assert_eq!(
            (link.provider.as_deref(), link.model.as_deref()),
            (Some("codex"), Some("gpt-5.5"))
        );
        for pr in [
            "owner/name/12",
            "owner/name%2312",
            "https://github.com/owner/name/pull/12/files",
        ] {
            let link = read(&format!("pr={pr}")).unwrap();
            assert_eq!(
                (link.pull_request, link.repository.unwrap().name()),
                (Some(12), "owner/name".to_owned())
            );
        }
        let elsewhere = read("prompt=x&repo=https://git.example.org/a/b/c").unwrap();
        assert_eq!(
            elsewhere.repository.unwrap().name(),
            "git.example.org/a/b/c"
        );
    }

    #[test]
    fn a_gitea_prompt_opens_the_exact_instance_and_can_be_shared_again() {
        let base = "http://git.example:3080/Code";
        let page = format!("{base}/Acme/Kit/pulls/7");
        let link = read(&format!("pr={page}/files%23diff")).unwrap();
        let repository = link.repository.unwrap();
        assert_eq!(repository.url(), format!("{base}/Acme/Kit"));
        assert_eq!(
            repository.pull_request_url(link.pull_request.unwrap()),
            page
        );
        let shared = write("Review", Some(&repository), None).unwrap();
        let decoded = read(shared.strip_prefix("vanish://new?").unwrap()).unwrap();
        assert_eq!(decoded.repository.as_ref(), Some(&repository));

        let project = |root: &str| {
            json!({
                "repositoryIdentity": {
                    "canonicalKey": "git.example:3080/code/acme/kit",
                    "locator": { "source": "git-remote", "remoteName": "origin",
                        "remoteUrl": format!("{root}/acme/kit.git") },
                }
            })
        };
        let branch = |root: &str| {
            json!({
                "branchPullRequest": { "projectId": "app", "repository": "acme/kit",
                    "number": 7, "url": format!("{root}/acme/kit/pulls/7") }
            })
        };
        for root in [
            base,
            "http://git.example:3080/code",
            "https://git.example:3080/Code",
            "http://git.example:3081/Code",
        ] {
            let server = with_projects(home(&[("chat", branch(root))]), &[("app", project(root))]);
            let servers = [Arc::new(server)];
            assert_eq!(
                project_of(&servers, &repository).is_some(),
                root == base,
                "{root}"
            );
            assert_eq!(
                chat_of(&servers, &repository, 7).is_some(),
                root == base,
                "{root}"
            );
        }
    }

    #[test]
    fn a_gitea_repository_uses_the_servers_web_url_for_an_ssh_alias() {
        let server = with_projects(
            home(&[]),
            &[(
                "app",
                json!({
                    "repositoryIdentity": {
                        "canonicalKey": "ssh.example/o/r",
                        "locator": { "source": "git-remote", "remoteName": "origin", "remoteUrl": "git@ssh.example:o/r.git" },
                        "webUrl": "https://forge:3000/Tea/O/R", "provider": "gitea",
                    }
                }),
            )],
        );
        let project = server.chats.projects.values().next().unwrap();
        let repo = LinkedRepository::of_project(project).unwrap();
        assert_eq!(repo.url(), "https://forge:3000/Tea/O/R");
        assert_eq!(
            repo.pull_request_url(7),
            "https://forge:3000/Tea/O/R/pulls/7"
        );
    }

    #[test]
    fn a_link_that_cannot_be_read_says_why() {
        let long = format!("prompt={}", "x".repeat(MAX_PROMPT + 1));
        for (query, why) in [
            ("", PromptLinkError::NoPrompt),
            ("prompt=%20", PromptLinkError::NoPrompt),
            ("repo=a/b", PromptLinkError::NoPrompt),
            ("prompt=%E2%80%8B", PromptLinkError::OnlyHidden),
            ("prompt=x&repo=../b", PromptLinkError::Repository),
            (
                "prompt=x&repo=https://me@github.com/a/b",
                PromptLinkError::Repository,
            ),
            (
                "prompt=x&repo=ssh://github.com/a/b",
                PromptLinkError::Repository,
            ),
            ("pr=a/b", PromptLinkError::PullRequest),
            (
                "pr=https://me@forge.test/a/b/pulls/3",
                PromptLinkError::PullRequest,
            ),
            (
                "pr=https://forge.test/base/../a/b/pulls/3",
                PromptLinkError::PullRequest,
            ),
            (
                "pr=https://forge.test/a/b/pulls/0",
                PromptLinkError::PullRequest,
            ),
            (
                "pr=https://github.com/a/b/issues/3",
                PromptLinkError::PullRequest,
            ),
            (long.as_str(), PromptLinkError::TooLong),
        ] {
            assert_eq!(read(query).unwrap_err(), why, "{query:.40}");
        }
    }

    #[test]
    fn hidden_characters_are_taken_out_and_counted() {
        // A zero-width space, a tag character and a joiner between letters.
        let seen = text("prompt=a%E2%80%8Bb%F3%A0%81%81c%E2%80%8Dd");
        assert_eq!((seen.text.as_str(), seen.hidden), ("abcd", 3));
        let family = "\u{1F468}\u{200D}\u{1F469}";
        assert_eq!(
            sanitize(family),
            LinkedPrompt {
                text: family.to_owned(),
                hidden: 0
            }
        );
        assert_eq!(sanitize("\n\n  - a\r\n  - b\n").text, "  - a\n  - b");
        assert_eq!(sanitize("\n  /review\nnow").text, "/review\nnow");
    }

    #[test]
    fn what_is_written_is_read_again() {
        let repository = LinkedRepository::read("owner/name").unwrap();
        let link = write(
            " See [Notes](vanish-context://v1/thread/t1) & go ",
            Some(&repository),
            Some(("codex", "gpt-5.5")),
        )
        .unwrap();
        let read = read(link.strip_prefix("vanish://new?").unwrap()).unwrap();
        assert_eq!(read.prompt.unwrap().text, "See Notes & go");
        assert_eq!(read.repository, Some(repository));
        assert_eq!(read.model.as_deref(), Some("gpt-5.5"));
        assert_eq!(write("  ", None, None), None);
        assert_eq!(write(&"x".repeat(MAX_PROMPT + 1), None, None), None);
    }
}
