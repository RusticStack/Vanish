//! What a client or an agent changes, and who may.

use crate::api::interactive;
use crate::model::{
    Action, CommentKind, FileViewedChange, LabelCandidates, Reaction, ReviewCommentDraft,
    ReviewerCandidates, ReviewerRequest, Stack, State, Summary, UpdateMethod, Verdict,
    ViewerPermissions,
};
use crate::pr::actions::ActionRequest;
use crate::pr::decode;
use crate::pr::reads::with_avatar;
use crate::pr::service::{
    MergeEvent, PullRequestRef, PullRequests, Resolved, Result, failed, refuse,
};
use crate::time;

const REVIEWER_REQUEST_REFUSAL: &str =
    "You need write access on this repository to ask for a review.";
const LABEL_CHANGE_REFUSAL: &str =
    "You need triage access on this repository to change its labels.";

fn action_refusal(action: Action) -> &'static str {
    match action {
        Action::Merge => "You need write access on this repository to merge.",
        Action::Ready => {
            "You need write access on this repository, or to have opened this change request, to mark it ready for review."
        }
        Action::Draft => {
            "You need write access on this repository, or to have opened this change request, to return it to a draft."
        }
        Action::Close => {
            "You need write access on this repository, or to have opened this change request, to close it."
        }
        Action::Reopen => {
            "You need write access on this repository, or to have opened this change request, to reopen it."
        }
        Action::UpdateBranch => {
            "You need write access on this repository, or to have opened this change request, to update its branch."
        }
        Action::EnableAutoMerge => {
            "Auto-merge needs write access on this repository, and the repository has to allow it."
        }
        Action::DisableAutoMerge => {
            "You need write access on this repository to stop it being merged for you once it is ready."
        }
        Action::Revert => "You need write access on this repository to open a revert pull request.",
        Action::DeleteBranch => {
            "You need write access on the source repository to delete its branch."
        }
        Action::ApproveWorkflows => {
            "You need write access on this repository to approve workflows from a fork pull request."
        }
    }
}

/// Whether `head` is the commit the client was looking at, which may be abbreviated.
fn is_head(head: &str, expected: &str) -> bool {
    let abbreviated = expected.len() >= 7 && expected.bytes().all(|b| b.is_ascii_hexdigit());
    if abbreviated {
        head.to_ascii_lowercase()
            .starts_with(&expected.to_ascii_lowercase())
    } else {
        head == expected
    }
}

impl PullRequests {
    async fn permissions_of(
        &self,
        resolved: &Resolved,
        operation: &'static str,
        include_update_branch: bool,
    ) -> Result<(ViewerPermissions, Option<String>)> {
        let api = &self.inner.api;
        if include_update_branch {
            match interactive(api.detail(&resolved.target)).await {
                Ok(core) => {
                    let mut access = core.access;
                    access.can_update_branch =
                        core.item.state == State::Open && core.viewer_can_update_branch;
                    return Ok((decode::permissions(&access), core.head_sha));
                }
                Err(error) if error.is_rate_limited() => return Err(failed(operation)(error)),
                Err(_) => {}
            }
        }
        let access = interactive(api.viewer_access(&resolved.target))
            .await
            .map_err(failed(operation))?;
        Ok((decode::permissions(&access), access.head_sha))
    }

    /// Refuses to act on a head the person has not seen.
    async fn pinned_head(
        &self,
        resolved: &Resolved,
        operation: &'static str,
        expected: Option<&str>,
        seen: Option<String>,
    ) -> Result<Option<String>> {
        let Some(expected) = expected else {
            return Ok(None);
        };
        let head = match seen {
            Some(seen)
                if self
                    .inner
                    .api
                    .github()
                    .admits_read(&resolved.target.host)
                    .await =>
            {
                Some(seen)
            }
            _ => {
                interactive(self.inner.api.detail(&resolved.target))
                    .await
                    .map_err(failed(operation))?
                    .head_sha
            }
        };
        match head {
            Some(head) if is_head(&head, expected) => Ok(Some(head)),
            head => Err(refuse(
                operation,
                format!(
                    "The head is now {}, not {expected}. Review the new commits first.",
                    head.as_deref().unwrap_or("unknown")
                ),
            )),
        }
    }

    pub async fn run_action(
        &self,
        reference: &PullRequestRef,
        mut request: ActionRequest,
    ) -> Result<Option<Summary>> {
        let operation = "runAction";
        let resolved = self.resolve(reference)?;
        let action = request.action;
        let stacked = request.stack_number.is_some();
        if stacked
            && (!matches!(
                action,
                Action::Merge
                    | Action::UpdateBranch
                    | Action::EnableAutoMerge
                    | Action::DisableAutoMerge
            ) || (request.expected_stack_heads.is_empty()
                && action != Action::DisableAutoMerge)
                || (action == Action::UpdateBranch
                    && request.update_method != Some(UpdateMethod::Rebase)))
        {
            return Err(refuse(
                operation,
                "This stack action is not supported or has no expected head revision.",
            ));
        }
        let (viewer, seen) = self
            .permissions_of(&resolved, operation, action == Action::UpdateBranch)
            .await?;
        let stack_rebase = stacked && action == Action::UpdateBranch;
        let allowed = if stack_rebase {
            viewer.stack_rebase == Some(true)
        } else {
            viewer.actions.contains(&action)
        };
        if !allowed {
            return Err(refuse(operation, action_refusal(action)));
        }
        if !stack_rebase
            && let Some(method) = request.update_method
            && !viewer.update_methods.unwrap_or_default().contains(&method)
        {
            return Err(refuse(operation, action_refusal(Action::UpdateBranch)));
        }
        request.expected_head_sha = self
            .pinned_head(
                &resolved,
                operation,
                request.expected_head_sha.as_deref(),
                seen,
            )
            .await?;
        let ran = self
            .inner
            .api
            .run_action(&resolved.target, &request, &self.inner.git)
            .await;
        if stacked {
            self.refresh_after_turn(&resolved.project.project_id, false);
        }
        // A failure may still have written, so what is held is dropped either way.
        self.changed(&resolved, "mutation");
        let summary = ran.map_err(failed(operation))?.map(|mut summary| {
            summary.project_id = resolved.project.project_id.clone();
            summary.repository = resolved.target.repository.clone();
            summary.observed_at = time::now_ms();
            summary.author = summary
                .author
                .map(|author| with_avatar(author, None, &resolved.target.host));
            summary
        });
        let summary = summary.filter(|_| !stacked);
        if action != Action::Merge {
            return Ok(summary);
        }
        let merged = summary.clone().filter(|s| s.state == State::Merged);
        let confirmed = match merged {
            Some(merged) if merged.merged_at.as_ref().is_some_and(Option::is_some) => Some(merged),
            merged => match self.summary(reference, true).await {
                Ok(read) if read.state == State::Merged => Some(read),
                _ => merged,
            },
        };
        if let Some(confirmed) = confirmed {
            let _ = self.inner.merges.send(MergeEvent {
                project_id: resolved.project.project_id.clone(),
                repository: resolved.target.repository.clone(),
                number: resolved.target.number,
                merged_at: confirmed
                    .merged_at
                    .clone()
                    .flatten()
                    .unwrap_or_else(|| time::iso(time::now_ms())),
            });
            return Ok(Some(confirmed));
        }
        Ok(summary)
    }

    pub async fn link_stack(&self, reference: &PullRequestRef) -> Result<Option<Stack>> {
        let resolved = self.resolve(reference)?;
        let linked = interactive(self.inner.api.link_stack(&resolved.target))
            .await
            .map_err(failed("linkStack"));
        if let Ok(Some(stack)) = &linked {
            for layer in &stack.layers {
                self.forget_pull_request(
                    &resolved.target.host,
                    &resolved.target.repository,
                    layer.number,
                );
            }
        }
        self.changed(&resolved, "mutation");
        linked
    }

    pub async fn comment(&self, reference: &PullRequestRef, body: &str) -> Result<()> {
        let operation = "comment";
        if body.trim().is_empty() {
            return Err(refuse(operation, "A comment cannot be empty."));
        }
        let resolved = self.resolve(reference)?;
        let (viewer, _) = self.permissions_of(&resolved, operation, false).await?;
        if !viewer.comment {
            return Err(refuse(
                operation,
                "You need write access on this repository to comment on a change request.",
            ));
        }
        let wrote = interactive(self.inner.api.comment(&resolved.target, body)).await;
        self.changed(&resolved, "mutation");
        wrote.map_err(failed(operation))
    }

    /// Rewrites the title, the description or whether maintainers may push.
    pub async fn update(
        &self,
        reference: &PullRequestRef,
        title: Option<&str>,
        body: Option<&str>,
        maintainer_can_modify: Option<bool>,
    ) -> Result<()> {
        let operation = "update";
        if title.is_none() && body.is_none() && maintainer_can_modify.is_none() {
            return Err(refuse(operation, "Nothing was changed."));
        }
        let resolved = self.resolve(reference)?;
        let wrote = interactive(self.inner.api.update_pull_request(
            &resolved.target,
            title,
            body,
            maintainer_can_modify,
        ))
        .await;
        self.changed(&resolved, "mutation");
        wrote.map_err(failed(operation))
    }

    pub async fn update_comment(
        &self,
        reference: &PullRequestRef,
        comment_id: &str,
        kind: CommentKind,
        body: &str,
    ) -> Result<()> {
        let operation = "updateComment";
        if body.trim().is_empty() {
            return Err(refuse(operation, "A comment cannot be empty."));
        }
        let resolved = self.resolve(reference)?;
        let wrote = interactive(self.inner.api.update_comment(
            &resolved.target,
            comment_id,
            kind,
            body,
        ))
        .await;
        self.changed(&resolved, "mutation");
        wrote.map_err(failed(operation))
    }

    pub async fn submit_review(
        &self,
        reference: &PullRequestRef,
        verdict: Verdict,
        body: &str,
        comments: &[ReviewCommentDraft],
        expected_head_sha: Option<&str>,
    ) -> Result<()> {
        let operation = "submitReview";
        if verdict != Verdict::Approve && body.trim().is_empty() && comments.is_empty() {
            return Err(refuse(
                operation,
                "A review needs a summary or at least one comment.",
            ));
        }
        let resolved = self.resolve(reference)?;
        let (viewer, seen) = self.permissions_of(&resolved, operation, false).await?;
        if !viewer.verdicts.contains(&verdict) {
            let label = match verdict {
                Verdict::Comment => "review",
                Verdict::Approve => "approve",
                Verdict::RequestChanges => "request changes on",
            };
            return Err(refuse(
                operation,
                format!("You need write access on this repository to {label} a change request."),
            ));
        }
        if !comments.is_empty() && !viewer.comment {
            return Err(refuse(
                operation,
                "You need write access on this repository to comment on a line of a change request.",
            ));
        }
        let head = self
            .pinned_head(&resolved, operation, expected_head_sha, seen)
            .await?;
        let wrote = interactive(self.inner.api.submit_review(
            &resolved.target,
            verdict,
            body,
            comments,
            head.as_deref(),
        ))
        .await;
        self.changed(&resolved, "mutation");
        wrote.map_err(failed(operation))
    }

    pub async fn reply_to_thread(
        &self,
        reference: &PullRequestRef,
        thread_id: &str,
        body: &str,
    ) -> Result<()> {
        let operation = "replyToThread";
        if body.trim().is_empty() {
            return Err(refuse(operation, "A reply cannot be empty."));
        }
        let resolved = self.resolve(reference)?;
        let (viewer, _) = self.permissions_of(&resolved, operation, false).await?;
        if !viewer.comment {
            return Err(refuse(
                operation,
                "You need write access on this repository to reply to a review conversation.",
            ));
        }
        let wrote = interactive(self.inner.api.reply(&resolved.target, thread_id, body)).await;
        self.changed(&resolved, "mutation");
        wrote.map_err(failed(operation))
    }

    pub async fn set_thread_resolution(
        &self,
        reference: &PullRequestRef,
        thread_id: &str,
        resolved_state: bool,
    ) -> Result<()> {
        let operation = "setThreadResolution";
        let resolved = self.resolve(reference)?;
        let (viewer, _) = self.permissions_of(&resolved, operation, false).await?;
        if !viewer.resolve {
            return Err(refuse(
                operation,
                "You need write access on this repository, or to have opened this change request, to resolve a review conversation.",
            ));
        }
        let wrote = interactive(self.inner.api.set_thread_resolution(
            &resolved.target,
            thread_id,
            resolved_state,
        ))
        .await;
        self.changed(&resolved, "mutation");
        wrote.map_err(failed(operation))
    }

    pub async fn set_reaction(
        &self,
        reference: &PullRequestRef,
        subject_id: Option<&str>,
        content: Reaction,
        reacted: bool,
    ) -> Result<()> {
        let resolved = self.resolve(reference)?;
        let wrote = interactive(self.inner.api.set_reaction(
            &resolved.target,
            subject_id,
            content,
            reacted,
        ))
        .await;
        self.changed(&resolved, "mutation");
        wrote.map_err(failed("setReaction"))
    }

    pub async fn reviewer_candidates(
        &self,
        reference: &PullRequestRef,
        query: Option<&str>,
    ) -> Result<ReviewerCandidates> {
        let operation = "reviewerCandidates";
        let resolved = self.resolve(reference)?;
        let (viewer, _) = self.permissions_of(&resolved, operation, false).await?;
        if !viewer.request_reviewers {
            return Err(refuse(operation, REVIEWER_REQUEST_REFUSAL));
        }
        interactive(self.inner.api.reviewer_candidates(&resolved.target, query))
            .await
            .map_err(failed(operation))
    }

    pub async fn request_reviewers(
        &self,
        reference: &PullRequestRef,
        reviewers: &[ReviewerRequest],
        requested: bool,
    ) -> Result<()> {
        let operation = "requestReviewers";
        let resolved = self.resolve(reference)?;
        let (viewer, _) = self.permissions_of(&resolved, operation, false).await?;
        if !viewer.request_reviewers {
            return Err(refuse(operation, REVIEWER_REQUEST_REFUSAL));
        }
        let wrote = interactive(self.inner.api.set_reviewer_request(
            &resolved.target,
            reviewers,
            requested,
        ))
        .await;
        self.changed(&resolved, "mutation");
        wrote.map_err(failed(operation))
    }

    pub async fn label_candidates(&self, reference: &PullRequestRef) -> Result<LabelCandidates> {
        let operation = "labelCandidates";
        let resolved = self.resolve(reference)?;
        let (viewer, _) = self.permissions_of(&resolved, operation, false).await?;
        if !viewer.labels {
            return Err(refuse(operation, LABEL_CHANGE_REFUSAL));
        }
        interactive(self.inner.api.label_candidates(&resolved.target))
            .await
            .map_err(failed(operation))
    }

    pub async fn set_labels(
        &self,
        reference: &PullRequestRef,
        labels: &[String],
        applied: bool,
    ) -> Result<()> {
        let operation = "setLabels";
        let resolved = self.resolve(reference)?;
        let (viewer, _) = self.permissions_of(&resolved, operation, false).await?;
        if !viewer.labels {
            return Err(refuse(operation, LABEL_CHANGE_REFUSAL));
        }
        let wrote = interactive(self.inner.api.set_labels(&resolved.target, labels, applied)).await;
        self.changed(&resolved, "mutation");
        wrote.map_err(failed(operation))
    }

    pub async fn set_files_viewed(
        &self,
        reference: &PullRequestRef,
        files: &[FileViewedChange],
    ) -> Result<()> {
        let resolved = self.resolve(reference)?;
        let wrote = interactive(self.inner.api.set_files_viewed(&resolved.target, files)).await;
        self.forget_files_viewed(&resolved.key);
        wrote.map_err(failed("setFilesViewed"))
    }
}
