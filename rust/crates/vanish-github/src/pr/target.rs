//! Which pull request a tool call or a link names.

use serde::Serialize;

use super::service::ProjectRepository;

/// What a caller passes: a URL, or a repository and a number.
#[derive(Debug, Clone, Default)]
pub struct TargetInput<'a> {
    pub url: Option<&'a str>,
    pub repository: Option<&'a str>,
    pub number: Option<u64>,
    pub host: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedTarget {
    pub host: String,
    pub repository: String,
    pub number: u64,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TargetError {
    #[error(
        "This is not a recognised pull request URL. For other HTTP(S) URLs, also pass repository and number."
    )]
    UrlInvalid,
    #[error("Pass either url, or both repository and number.")]
    Incomplete,
    #[error("This thread's project has no recognised remote. Pass host or url.")]
    HostRequired,
    #[error("Pass repository as owner/repo, without the host.")]
    RepositoryInvalid,
}

/// The pull request a `/owner/repo/pull/12` page URL names. GitHub Enterprise Server runs on any
/// host name, so the path alone decides.
#[must_use]
pub fn parse_url(raw: &str) -> Option<(String, String, u64)> {
    let url = url::Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let mut path = url.path_segments()?;
    let (owner, name, pull, number) = (path.next()?, path.next()?, path.next()?, path.next()?);
    if pull != "pull" || owner.is_empty() || name.is_empty() {
        return None;
    }
    let number = number.parse().ok().filter(|number| *number > 0)?;
    Some((
        url.host_str()?.to_ascii_lowercase(),
        format!("{owner}/{name}").to_ascii_lowercase(),
        number,
    ))
}

/// The host of a project on `github.com` or an Enterprise Server: a bare number names a pull
/// request of the project's own repository.
///
/// # Errors
/// When the input does not say which pull request is meant.
pub fn resolve(
    input: &TargetInput<'_>,
    project: Option<&ProjectRepository>,
) -> Result<ResolvedTarget, TargetError> {
    let project_host = project.map(|project| project.host.to_ascii_lowercase());
    if let Some(raw) = input.url {
        if let Some((host, repository, number)) = parse_url(raw) {
            return Ok(ResolvedTarget {
                host,
                repository,
                number,
                url: raw.to_owned(),
            });
        }
        // Another page of GitHub is not a pull request; another site may be a mirror of one.
        let url = url::Url::parse(raw).map_err(|_| TargetError::UrlInvalid)?;
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        let github = host == "github.com" || project_host.as_deref() == Some(&host);
        let (Some(repository), Some(number)) = (input.repository, input.number) else {
            return Err(TargetError::UrlInvalid);
        };
        if github || !matches!(url.scheme(), "http" | "https") {
            return Err(TargetError::UrlInvalid);
        }
        return Ok(ResolvedTarget {
            host,
            repository: repository.trim().to_ascii_lowercase(),
            number,
            url: raw.to_owned(),
        });
    }
    let own = project
        .filter(|_| {
            input
                .host
                .is_none_or(|host| Some(host.to_ascii_lowercase()) == project_host)
        })
        .map(|project| project.repository.as_str());
    let (Some(repository), Some(number)) = (input.repository.or(own), input.number) else {
        return Err(TargetError::Incomplete);
    };
    let host = input
        .host
        .map(str::to_ascii_lowercase)
        .or(project_host)
        .ok_or(TargetError::HostRequired)?;
    let repository = repository.trim().to_ascii_lowercase();
    if repository.split('/').count() != 2 || !super::api::addressable(&repository) {
        return Err(TargetError::RepositoryInvalid);
    }
    let url = format!("https://{host}/{repository}/pull/{number}");
    Ok(ResolvedTarget {
        host,
        repository,
        number,
        url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_urls_and_bare_numbers() {
        let project = ProjectRepository {
            project_id: "p".into(),
            project_title: "P".into(),
            cwd: ".".into(),
            host: "github.com".into(),
            repository: "Owner/Repo".into(),
        };
        let url = TargetInput {
            url: Some("https://GitHub.com/A/B/pull/7/files"),
            ..TargetInput::default()
        };
        let found = resolve(&url, None).map(|t| (t.host, t.repository, t.number));
        assert_eq!(found, Ok(("github.com".into(), "a/b".into(), 7)));
        let bare = TargetInput {
            number: Some(3),
            ..TargetInput::default()
        };
        assert_eq!(
            resolve(&bare, Some(&project)).map(|t| t.url),
            Ok("https://github.com/owner/repo/pull/3".to_owned())
        );
        assert_eq!(resolve(&bare, None), Err(TargetError::Incomplete));
        let issue = TargetInput {
            url: Some("https://github.com/a/b/issues/7"),
            repository: Some("a/b"),
            number: Some(7),
            ..TargetInput::default()
        };
        assert_eq!(resolve(&issue, None), Err(TargetError::UrlInvalid));
    }
}
