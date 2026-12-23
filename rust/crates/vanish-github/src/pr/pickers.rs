//! The lists behind the reviewer, label, author and reference pickers.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::api::{PullApi, Target, owner_name};
use super::decode;
use crate::api::answer_error;
use crate::documents::document;
use crate::error::{Error, Result, is_not_found_only};
use crate::model::*;
use crate::value::*;

/// Quotes a phrase for GitHub search.
pub(crate) fn search_phrase(query: &str) -> String {
    format!("\"{}\"", query.replace('\\', "\\\\").replace('"', "\\\""))
}

fn reviewer_candidates(repository: &Value, query: Option<&str>) -> ReviewerCandidates {
    let pr = repository.get("pullRequest").unwrap_or(&Value::Null);
    let author = pr.pointer("/author/login").and_then(Value::as_str);
    let mut held = HashSet::new();
    let mut candidates = Vec::new();
    for request in nodes(pr, "reviewRequests") {
        let Some(raw) = object(request, "requestedReviewer") else {
            continue;
        };
        let slug = trimmed(raw, "slug");
        let Some(id) = slug.clone().or_else(|| trimmed(raw, "login")) else {
            continue;
        };
        let team = slug.is_some();
        held.insert((team, id.clone()));
        candidates.push(Reviewer {
            login: if team {
                trimmed(raw, "combinedSlug").unwrap_or_else(|| id.clone())
            } else {
                id.clone()
            },
            kind: if team { "team" } else { "user" }.to_owned(),
            name: trimmed(raw, "teamName").or_else(|| trimmed(raw, "name")),
            avatar_url: trimmed(raw, "teamAvatarUrl").or_else(|| trimmed(raw, "avatarUrl")),
            is_requested: true,
            id,
        });
    }
    let mut matches = HashSet::new();
    for node in nodes(repository, "assignableUsers") {
        let Some(login) = trimmed(node, "login") else {
            continue;
        };
        matches.insert(login.clone());
        if Some(login.as_str()) == author || !held.insert((false, login.clone())) {
            continue;
        }
        candidates.push(Reviewer {
            id: login.clone(),
            kind: "user".to_owned(),
            name: trimmed(node, "name"),
            avatar_url: trimmed(node, "avatarUrl"),
            is_requested: false,
            login,
        });
    }
    if query.is_some_and(|query| !query.trim().is_empty()) {
        candidates.retain(|c| c.kind == "user" && matches.contains(&c.id));
    }
    ReviewerCandidates {
        candidates,
        truncated: repository
            .pointer("/assignableUsers/pageInfo/hasNextPage")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

fn has_more(value: &Value, connection: &str) -> bool {
    value
        .get(connection)
        .and_then(|c| c.pointer("/pageInfo/hasNextPage"))
        == Some(&Value::Bool(true))
}

fn label_candidates(repository: &Value) -> LabelCandidates {
    let applied: Vec<String> = repository
        .get("pullRequest")
        .into_iter()
        .flat_map(|pr| nodes(pr, "labels"))
        .filter_map(|label| trimmed(label, "name"))
        .collect();
    let listed: Vec<LabelCandidate> = nodes(repository, "labels")
        .filter_map(|node| {
            let name = trimmed(node, "name")?;
            Some(LabelCandidate {
                is_applied: applied.contains(&name),
                color: trimmed(node, "color"),
                description: trimmed(node, "description"),
                name,
            })
        })
        .collect();
    let mut candidates: Vec<LabelCandidate> = applied
        .iter()
        .filter(|name| !listed.iter().any(|c| &c.name == *name))
        .map(|name| LabelCandidate {
            name: name.clone(),
            is_applied: true,
            ..LabelCandidate::default()
        })
        .collect();
    candidates.extend(listed);
    LabelCandidates {
        candidates,
        truncated: has_more(repository, "labels"),
    }
}

fn reference_candidate(node: &Value) -> Option<ReferenceCandidate> {
    let number = count(node, "number");
    let (kind, state) = match text(node, "__typename") {
        "Issue" => (
            "issue",
            if text(node, "issueState") == "OPEN" {
                "open"
            } else {
                "closed"
            },
        ),
        "PullRequest" => (
            "change-request",
            match text(node, "pullRequestState") {
                "OPEN" => "open",
                "MERGED" => "merged",
                _ => "closed",
            },
        ),
        _ => return None,
    };
    Some(ReferenceCandidate {
        reference: format!("#{number}"),
        kind: kind.to_owned(),
        number,
        title: owned(node, "title"),
        state: state.to_owned(),
    })
}

impl PullApi {
    /// Asks with the reserve, since a person is waiting on an open picker.
    async fn picker(
        &self,
        host: &str,
        operation: &'static str,
        name: &str,
        variables: Value,
    ) -> Result<Value> {
        let data = self.gql(host, operation, name, variables, true).await?;
        object(&data, "repository")
            .cloned()
            .ok_or_else(|| Error::NotFound {
                host: host.to_owned(),
                operation,
                github_errors: Vec::new(),
                account: None,
                repository_visible: false,
            })
    }

    pub async fn reviewer_candidates(
        &self,
        t: &Target,
        query: Option<&str>,
    ) -> Result<ReviewerCandidates> {
        let mut variables = t.variables_value();
        variables["query"] = json!(query);
        let repository = self
            .picker(
                &t.host,
                "listReviewerCandidates",
                "ReviewerCandidates",
                variables,
            )
            .await?;
        Ok(reviewer_candidates(&repository, query))
    }

    pub async fn label_candidates(&self, t: &Target) -> Result<LabelCandidates> {
        let repository = self
            .picker(
                &t.host,
                "listLabelCandidates",
                "LabelCandidates",
                t.variables_value(),
            )
            .await?;
        Ok(label_candidates(&repository))
    }

    pub async fn repository_labels(
        &self,
        host: &str,
        repository: &str,
        query: Option<&str>,
    ) -> Result<Page<Label>> {
        let (owner, name) = owner_name(repository);
        let variables = json!({ "owner": owner, "name": name, "query": query });
        let found = self
            .picker(host, "listRepositoryLabels", "RepositoryLabels", variables)
            .await?;
        Ok(Page {
            items: nodes(&found, "labels")
                .filter_map(|node| {
                    Some(Label {
                        name: trimmed(node, "name")?,
                        color: trimmed(node, "color"),
                        description: None,
                    })
                })
                .collect(),
            truncated: has_more(&found, "labels"),
        })
    }

    pub async fn repository_authors(
        &self,
        host: &str,
        repository: &str,
        query: Option<&str>,
    ) -> Result<Page<Actor>> {
        let (owner, name) = owner_name(repository);
        let variables = json!({ "owner": owner, "name": name, "query": query });
        let found = self
            .picker(
                host,
                "searchRepositoryAuthors",
                "RepositoryAuthors",
                variables,
            )
            .await?;
        Ok(Page {
            items: nodes(&found, "mentionableUsers")
                .filter_map(decode::actor)
                .collect(),
            truncated: has_more(&found, "mentionableUsers"),
        })
    }

    /// Issues and pull requests for `#` completion; a number is also looked up directly.
    pub async fn repository_references(
        &self,
        host: &str,
        repository: &str,
        query: Option<&str>,
    ) -> Result<Page<ReferenceCandidate>> {
        let operation = "searchRepositoryReferences";
        let (owner, name) = owner_name(repository);
        let typed = query.map(str::trim).unwrap_or_default();
        let digits = !typed.is_empty() && typed.bytes().all(|b| b.is_ascii_digit());
        let number = typed
            .parse::<u64>()
            .ok()
            .filter(|n| digits && *n > 0 && *n <= 2_147_483_647);
        let mut search = format!("repo:{repository}");
        if !typed.is_empty() && !digits {
            search.push_str(" in:title ");
            search.push_str(&search_phrase(typed));
        }
        search.push_str(" sort:updated-desc");
        let ask = |exact: bool| {
            let variables = json!({
                "owner": owner,
                "name": name,
                "q": search,
                "number": number.filter(|_| exact).unwrap_or(0),
                "exact": exact,
            });
            self.github().graphql(
                host,
                operation,
                document("RepositoryReferences"),
                variables,
                true,
            )
        };
        let mut answer = ask(number.is_some()).await?;
        if number.is_some() && is_not_found_only(&answer.errors) {
            answer = ask(false).await?;
        }
        if !answer.errors.is_empty() {
            return Err(answer_error(host, operation, answer));
        }
        let data = answer.data;
        let exact = data
            .pointer("/repository/issueOrPullRequest")
            .filter(|node| !node.is_null());
        Ok(Page {
            items: exact
                .into_iter()
                .chain(nodes(&data, "search"))
                .filter_map(reference_candidate)
                .collect(),
            truncated: has_more(&data, "search"),
        })
    }
}
