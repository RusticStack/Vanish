//! The list fields are deliberate. Asking gt for reviews or merged_by on
//! the list would turn one lookup into a request for every row in the repo.

use serde_json::Value;

use super::{Gitea, unreadable, valid_repo};
use crate::Result;
use crate::checks;
use crate::model::{
    Actor, Check, CheckStatus, Comment, CommentKind, Mergeability, ReviewDecision, State,
};
use crate::pull::{Detail, PullRef, PullRequest};
use crate::value::{count, flag, owned, text, trimmed};
use crate::watch::Fingerprint;

const FIELDS: &str = "number,url,title,state,merged,draft,mergeable,mergeable_state,head,base,head_sha,head_repo,author,updated_at,merged_at,merge_commit_sha,comments";
const COMMENTS: &str = "id,author,body,created_at,updated_at,url";
const REVIEWS: &str = "id,author,body,submitted_at,state,url,dismissed,comments_count";

fn rows(value: &Value) -> Result<&[Value]> {
    value.as_array().map(Vec::as_slice).ok_or_else(unreadable)
}

/// Avoid carrying signed artifact links or embedded credentials into logs or snapshots.
fn link(value: &Value) -> Option<String> {
    let url = url::Url::parse(text(value, "url")).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none())
    .then(|| url.to_string())
}

fn decode(host: &str, slug: &str, raw: &Value) -> Result<PullRequest> {
    let number = count(raw, "number");
    let url = text(raw, "url");
    let page = PullRef::from_url(url).ok_or_else(unreadable)?;
    if page.number != number
        || page.host != host
        || !page.repository.eq_ignore_ascii_case(slug)
        || url.contains(['?', '#'])
    {
        return Err(unreadable());
    }
    // A saved snapshot must be readable by the client again.
    if ["title", "head", "base"]
        .into_iter()
        .any(|key| vanish_contracts::check::js_trim(text(raw, key)).is_empty())
    {
        return Err(unreadable());
    }
    let state = match text(raw, "state") {
        "merged" => State::Merged,
        "closed" if flag(raw, "merged") => State::Merged,
        "closed" => State::Closed,
        "open" => State::Open,
        _ => return Err(unreadable()),
    };
    let head_repository = trimmed(raw, "head_repo").filter(|s| valid_repo(s));
    let head_repository_owner = head_repository
        .as_ref()
        .and_then(|repo| repo.split_once('/'))
        .map(|(owner, _)| owner.to_owned());
    let mergeability = match text(raw, "mergeable_state") {
        "dirty" => Mergeability::Conflicting,
        "clean" => Mergeability::Mergeable,
        _ if flag(raw, "mergeable") => Mergeability::Mergeable,
        _ => Mergeability::Unknown,
    };
    let updated_at = owned(raw, "updated_at");
    let fingerprint = Fingerprint {
        status: format!(
            "{state:?} {mergeability:?} {updated_at} {}",
            text(raw, "head_sha")
        ),
        remarks: format!("{updated_at} {}", count(raw, "comments")),
    };
    let review_decision = match text(raw, "review_decision") {
        "approved" => Some(ReviewDecision::Approved),
        "changes_requested" => Some(ReviewDecision::ChangesRequested),
        "review_required" => Some(ReviewDecision::ReviewRequired),
        _ => None,
    };
    Ok(PullRequest {
        host: host.to_owned(),
        repository: slug.to_owned(),
        number,
        url: url.to_owned(),
        title: owned(raw, "title"),
        state,
        is_draft: flag(raw, "draft"),
        mergeability,
        review_decision,
        head_branch: owned(raw, "head"),
        base_branch: owned(raw, "base"),
        head_sha: trimmed(raw, "head_sha"),
        is_cross_repository: head_repository
            .as_ref()
            .is_none_or(|name| !name.eq_ignore_ascii_case(slug)),
        head_repository,
        head_repository_owner,
        author: trimmed(raw, "author"),
        closed_at: (state == State::Closed).then(|| updated_at.clone()),
        updated_at,
        merged_at: trimmed(raw, "merged_at"),
        merged_by: trimmed(raw, "merged_by"),
        merge_commit_sha: trimmed(raw, "merge_commit_sha"),
        fingerprint,
        ..PullRequest::default()
    })
}

fn remark(raw: &Value, kind: CommentKind) -> Option<Comment> {
    let id = raw["id"].as_u64()?;
    let review = kind == CommentKind::Review;
    let created_at = trimmed(raw, if review { "submitted_at" } else { "created_at" })?;
    let review_state = if flag(raw, "dismissed") {
        "DISMISSED"
    } else {
        match text(raw, "state").to_ascii_uppercase().as_str() {
            "APPROVED" | "APPROVE" => "APPROVED",
            "REQUEST_CHANGES" | "CHANGES_REQUESTED" => "CHANGES_REQUESTED",
            "PENDING" | "REQUEST_REVIEW" => return None,
            _ => "COMMENTED",
        }
    };
    Some(Comment {
        id: format!("gt-{kind:?}-{id}"),
        kind,
        body: owned(raw, "body"),
        author: trimmed(raw, "author").map(|login| Actor { login }),
        edited_at: trimmed(raw, "updated_at").filter(|time| time != &created_at),
        created_at,
        url: link(raw),
        path: trimmed(raw, "path"),
        review_state: review.then(|| review_state.to_owned()),
    })
}

impl Gitea {
    pub(crate) async fn list(
        &self,
        host: &str,
        slug: &str,
        head: Option<&str>,
    ) -> Result<Vec<PullRequest>> {
        let mut args = vec![
            "pr",
            "list",
            "--state",
            "all",
            "--sort",
            "recentupdate",
            "--limit",
            "50",
            "--json",
            FIELDS,
        ];
        if let Some(head) = head {
            args.extend(["--head", head]);
        }
        let data = self.read(host, slug, &args).await?;
        rows(&data)?
            .iter()
            .map(|row| decode(host, slug, row))
            .collect()
    }

    pub(crate) async fn pull_request(&self, reference: &PullRef) -> Result<PullRequest> {
        let fields = format!("{FIELDS},review_decision,merged_by");
        let data = self
            .read(
                &reference.host,
                &reference.repository,
                &[
                    "pr",
                    "view",
                    &reference.number.to_string(),
                    "--json",
                    &fields,
                ],
            )
            .await?;
        let pull = decode(&reference.host, &reference.repository, &data)?;
        if pull.number != reference.number {
            return Err(unreadable());
        }
        Ok(pull)
    }

    pub(crate) async fn subject(&self, reference: &PullRef) -> Result<(String, String)> {
        let data = self
            .read(
                &reference.host,
                &reference.repository,
                &[
                    "issue",
                    "view",
                    &reference.number.to_string(),
                    "--json",
                    "title,body",
                ],
            )
            .await?;
        Ok((owned(&data, "title"), owned(&data, "body")))
    }

    pub(crate) async fn detail(&self, reference: &PullRef) -> Result<Detail> {
        let viewer = self.account(&reference.host).await?;
        let mut pull = self.pull_request(reference).await?;
        let mut checks = Vec::new();
        if pull.state == State::Open {
            let data = self
                .read(
                    &reference.host,
                    &reference.repository,
                    &[
                        "pr",
                        "checks",
                        &reference.number.to_string(),
                        "--json",
                        "name,state,description,url,sha",
                    ],
                )
                .await?;
            for raw in rows(&data)? {
                if let Some(sha) = trimmed(raw, "sha")
                    && pull.head_sha.as_ref().is_some_and(|head| *head != sha)
                {
                    // A push landed between the two CLI reads.
                    return Err(unreadable());
                }
                let status = match text(raw, "state") {
                    "success" => CheckStatus::Success,
                    "skipped" => CheckStatus::Skipped,
                    "warning" | "failure" | "error" => CheckStatus::Failure,
                    "" => return Err(unreadable()),
                    _ => CheckStatus::Pending,
                };
                checks.push(Check {
                    name: trimmed(raw, "name").ok_or_else(unreadable)?,
                    status,
                    description: trimmed(raw, "description"),
                    url: link(raw),
                    ..Check::default()
                });
            }
            checks.sort_by_key(|check| check.status != CheckStatus::Failure);
            pull.checks_state = checks::summary(checks.iter().map(|c| c.status));
            pull.fingerprint
                .status
                .push_str(&format!(" {:?} {checks:?}", pull.review_decision));
        }
        Ok(Detail {
            pull_request: pull,
            checks,
            viewer: Some(viewer),
            merge_queue_removal: None,
        })
    }

    async fn comments(
        &self,
        reference: &PullRef,
        command: &[&str],
        fields: &str,
    ) -> Result<Vec<Value>> {
        let mut found = Vec::new();
        let number = reference.number.to_string();
        // One look past the cap distinguishes exactly 500 from a truncated reading.
        for page in 1..=11 {
            let page = page.to_string();
            let mut args = command.to_vec();
            args.extend([&number, "--limit", "50", "--page", &page, "--json", fields]);
            let items = self
                .read(&reference.host, &reference.repository, &args)
                .await?;
            let items = rows(&items)?;
            if found.len() + items.len() > 500 {
                break;
            }
            found.extend_from_slice(items);
            if items.len() < 50 {
                return Ok(found);
            }
        }
        // Never advance a watch's cursor over unseen comments.
        Err(crate::Error::failed(
            "The pull request has too many comments for one reading.",
        ))
    }

    pub(crate) async fn remarks(&self, reference: &PullRef) -> Result<Vec<Comment>> {
        let (comments, reviews) = tokio::try_join!(
            self.comments(reference, &["pr", "comment", "list"], COMMENTS),
            self.comments(reference, &["pr", "review", "list"], REVIEWS)
        )?;
        let mut remarks: Vec<_> = comments
            .iter()
            .filter_map(|row| remark(row, CommentKind::IssueComment))
            .collect();
        remarks.extend(
            reviews
                .iter()
                .filter_map(|row| remark(row, CommentKind::Review)),
        );
        if reviews.iter().any(|row| count(row, "comments_count") > 0) {
            let inline = self
                .comments(
                    reference,
                    &["pr", "review", "comments"],
                    &format!("{COMMENTS},path"),
                )
                .await?;
            remarks.extend(
                inline
                    .iter()
                    .filter_map(|row| remark(row, CommentKind::ReviewComment)),
            );
        }
        remarks.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        Ok(remarks)
    }
}

#[test]
fn gitea_rejects_an_incomplete_snapshot_before_replacing_the_last_reading() {
    let host = "https://git.example:3080/Code";
    let valid = serde_json::json!({
        "number": 7, "url": format!("{host}/owner/repo/pulls/7"), "state": "open",
        "title": "Keep the last checks", "head": "feature", "base": "main",
    });
    assert!(decode(host, "owner/repo", &valid).is_ok());
    for key in ["title", "head", "base"] {
        let mut row = valid.clone();
        row[key] = Value::Null;
        assert!(decode(host, "owner/repo", &row).is_err());
        row[key] = Value::from(" \u{feff}\t");
        assert!(decode(host, "owner/repo", &row).is_err());
    }
}
