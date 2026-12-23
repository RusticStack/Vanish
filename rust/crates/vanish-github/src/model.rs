//! The shapes that go over the wire, kept local until `vanish-contracts` takes them over.
//! Field names and the difference between an absent and a `null` field follow
//! `packages/contracts`.

// The enum macro cannot mark a default variant, so the defaults are written out.
#![allow(clippy::derivable_impls)]

use serde::{Deserialize, Serialize};

macro_rules! names {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $text)] $variant),+ }

        impl $name {
            #[must_use]
            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }
    };
}

macro_rules! wire {
    ($($(#[$meta:meta])* pub struct $name:ident { $($body:tt)* })+) => {
        $(
            $(#[$meta])*
            #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
            #[serde(rename_all = "camelCase", default)]
            pub struct $name { $($body)* }
        )+
    };
}

names!(State { Open = "open", Closed = "closed", Merged = "merged" });
impl Default for State {
    fn default() -> Self {
        Self::Open
    }
}
names!(Mergeability { Mergeable = "mergeable", Conflicting = "conflicting", Unknown = "unknown" });
impl Default for Mergeability {
    fn default() -> Self {
        Self::Unknown
    }
}
names!(ReviewDecision {
    Approved = "approved",
    ChangesRequested = "changes-requested",
    ReviewRequired = "review-required",
});
names!(ChecksState { Passing = "passing", Failing = "failing", Pending = "pending" });
names!(CheckStatus {
    Pending = "pending",
    ActionRequired = "action-required",
    Success = "success",
    Failure = "failure",
    Skipped = "skipped",
    Neutral = "neutral",
    Cancelled = "cancelled",
});
impl Default for CheckStatus {
    fn default() -> Self {
        Self::Neutral
    }
}
names!(MergeMethod { Merge = "merge", Squash = "squash", Rebase = "rebase" });
names!(UpdateMethod { Merge = "merge", Rebase = "rebase" });
names!(Action {
    Merge = "merge",
    Ready = "ready",
    Draft = "draft",
    Close = "close",
    Reopen = "reopen",
    DeleteBranch = "delete-branch",
    UpdateBranch = "update-branch",
    EnableAutoMerge = "enable-auto-merge",
    DisableAutoMerge = "disable-auto-merge",
    Revert = "revert",
    ApproveWorkflows = "approve-workflows",
});
names!(Verdict { Comment = "comment", Approve = "approve", RequestChanges = "request-changes" });
names!(ReviewerKind { User = "user", Team = "team" });
names!(Reaction {
    ThumbsUp = "thumbs-up",
    ThumbsDown = "thumbs-down",
    Laugh = "laugh",
    Hooray = "hooray",
    Confused = "confused",
    Heart = "heart",
    Rocket = "rocket",
    Eyes = "eyes",
});
names!(ViewedState { Unviewed = "unviewed", Viewed = "viewed", Dismissed = "dismissed" });
impl Default for ViewedState {
    fn default() -> Self {
        Self::Unviewed
    }
}
names!(ListState { All = "all", Open = "open", Closed = "closed", Merged = "merged" });
impl Default for ListState {
    fn default() -> Self {
        Self::Open
    }
}
names!(Involvement { All = "all", Reviewing = "reviewing", Authored = "authored" });
impl Default for Involvement {
    fn default() -> Self {
        Self::All
    }
}
names!(CommentKind {
    IssueComment = "issue-comment",
    ReviewComment = "review-comment",
    Review = "review",
});
impl Default for CommentKind {
    fn default() -> Self {
        Self::IssueComment
    }
}

wire! {
    pub struct Actor {
        pub login: String,
        pub name: Option<String>,
        pub avatar_url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub is_bot: Option<bool>,
    }

    pub struct Label {
        pub name: String,
        pub color: Option<String>,
        /// Issues leave it out; pull requests send it, `null` when there is none.
        #[serde(skip_serializing_if = "Option::is_none")]
        pub description: Option<Option<String>>,
    }

    pub struct Check {
        pub name: String,
        pub status: CheckStatus,
        pub description: Option<String>,
        pub url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub required: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub placeholder: Option<bool>,
    }

    pub struct MergeCapabilities {
        pub merge: bool,
        pub squash: bool,
        pub rebase: bool,
    }

    pub struct MergeQueueEntry {
        pub state: String,
        pub position: u64,
    }

    pub struct MergeQueueRemoval {
        pub id: String,
        pub removed_at: String,
        pub reason: Option<String>,
    }

    pub struct StackMembership {
        pub number: u64,
        pub size: u64,
        pub base: String,
        pub position: u64,
    }

    pub struct StackLayer {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub is_draft: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub head_sha: Option<String>,
        pub number: u64,
        pub head_branch: String,
        pub state: State,
    }

    pub struct Stack {
        pub id: String,
        pub number: u64,
        pub url: String,
        pub base: String,
        pub layers: Vec<StackLayer>,
    }

    pub struct StackHead {
        pub number: u64,
        pub head_sha: String,
    }

    /// A row of a listing, before it is tied to a project.
    pub struct ListItem {
        #[serde(skip)]
        pub node_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub stack: Option<StackMembership>,
        pub number: u64,
        pub title: String,
        pub url: String,
        pub author: Option<Actor>,
        pub head_branch: String,
        pub base_branch: String,
        pub state: State,
        pub is_draft: bool,
        pub mergeability: Mergeability,
        pub review_decision: Option<ReviewDecision>,
        pub additions: u64,
        pub deletions: u64,
        pub created_at: String,
        pub updated_at: String,
        pub review_request_logins: Vec<String>,
        pub has_team_review_request: bool,
        pub labels: Vec<Label>,
        pub checks_state: Option<ChecksState>,
    }

    pub struct ViewerAccess {
        pub auto_merge_allowed: bool,
        pub can_write: bool,
        pub can_delete_branch: bool,
        pub can_triage: bool,
        pub can_update: bool,
        pub did_author: bool,
        pub can_update_branch: bool,
        pub can_merge_now: bool,
        pub approval_advisory: bool,
        pub head_sha: Option<String>,
    }

    pub struct ViewerPermissions {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub stack_rebase: Option<bool>,
        pub actions: Vec<Action>,
        pub comment: bool,
        pub resolve: bool,
        pub verdicts: Vec<Verdict>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub approval_advisory: Option<bool>,
        pub request_reviewers: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub update_methods: Option<Vec<UpdateMethod>>,
        pub labels: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub maintainer_edits: Option<bool>,
    }

    pub struct Summary {
        pub provider: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub project_id: String,
        pub repository: String,
        pub number: u64,
        pub title: String,
        pub url: String,
        pub state: State,
        pub head_branch: String,
        pub base_branch: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub closed_at: Option<Option<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub merged_at: Option<Option<String>>,
        pub updated_at: String,
        pub observed_at: i64,
        pub is_draft: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub author: Option<Actor>,
        pub additions: u64,
        pub deletions: u64,
        pub changed_files: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub review_decision: Option<ReviewDecision>,
        pub checks_state: Option<ChecksState>,
        pub mergeability: Mergeability,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub stack: Option<StackMembership>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub head_sha: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub auto_merge_enabled: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub auto_merge_method: Option<MergeMethod>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub merge_queue: Option<MergeQueueEntry>,
    }

    /// Everything the detail screen shows.
    pub struct Detail {
        pub provider: String,
        pub capabilities: serde_json::Value,
        pub project_id: String,
        pub project_title: String,
        pub workspace_root: String,
        pub repository: String,
        pub number: u64,
        pub title: String,
        pub body: String,
        pub url: String,
        pub author: Option<Actor>,
        pub state: State,
        pub is_draft: bool,
        pub mergeability: Mergeability,
        pub additions: u64,
        pub deletions: u64,
        pub changed_files: u64,
        pub head_branch: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub head_repository_name_with_owner: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub head_sha: Option<String>,
        pub base_branch: String,
        pub created_at: String,
        pub updated_at: String,
        pub observed_at: i64,
        pub merged_at: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub merge_commit_sha: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub merged_by: Option<Actor>,
        pub closed_at: Option<String>,
        pub reviewers: Vec<Actor>,
        pub labels: Vec<Label>,
        pub checks: Vec<Check>,
        pub merge_capabilities: MergeCapabilities,
        pub viewer_permissions: ViewerPermissions,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub viewer: Option<String>,
        pub base_comparison: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub behind_by: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub auto_merge_enabled: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub auto_merge_method: Option<MergeMethod>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub merge_queue: Option<MergeQueueEntry>,
        pub maintainer_can_modify: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub workflow_approvals_required: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub merge_queue_removal: Option<MergeQueueRemoval>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub review_decision: Option<ReviewDecision>,
    }

    pub struct Checks {
        pub state: State,
        pub checks: Vec<Check>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub workflow_approvals_required: Option<usize>,
        pub observed_at: i64,
    }

    pub struct ReactionGroup {
        pub content: Option<Reaction>,
        pub count: u64,
        pub actors: Vec<String>,
        pub viewer_has_reacted: bool,
    }

    pub struct Comment {
        pub id: String,
        pub kind: CommentKind,
        pub author: Option<Actor>,
        pub body: String,
        pub created_at: String,
        pub edited_at: Option<String>,
        pub url: Option<String>,
        pub path: Option<String>,
        pub review_state: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub reactions: Option<Vec<ReactionGroup>>,
    }

    pub struct ThreadComment {
        pub id: String,
        pub author: Option<Actor>,
        pub body: String,
        pub created_at: String,
        pub edited_at: Option<String>,
        pub url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub review_url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub reactions: Option<Vec<ReactionGroup>>,
    }

    pub struct ReviewThread {
        pub id: String,
        pub path: String,
        pub line: Option<u64>,
        pub side: String,
        pub is_resolved: bool,
        pub is_outdated: bool,
        pub comments: Vec<ThreadComment>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub comment_count: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub next_comments_cursor: Option<String>,
    }

    pub struct ThreadCommentsPage {
        pub comments: Vec<ThreadComment>,
        pub hidden_count: usize,
        pub next_cursor: Option<String>,
    }

    pub struct Commit {
        pub oid: String,
        pub message_headline: String,
        pub committed_date: String,
        pub authors: Vec<Actor>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub additions: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub deletions: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub changed_files: Option<u64>,
    }

    pub struct RemarkCursor {
        pub comments_after: Option<String>,
        pub reviews_after: Option<String>,
    }

    pub struct Activity {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub author: Option<Actor>,
        pub comments: Vec<Comment>,
        pub comment_count: u64,
        pub comments_truncated: bool,
        pub review_threads: Vec<ReviewThread>,
        pub review_threads_truncated: bool,
        pub commits: Vec<Commit>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub reviewers: Option<Vec<Actor>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub reactions: Option<Vec<ReactionGroup>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub remarks_read_at: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub next_remarks: Option<RemarkCursor>,
    }

    pub struct OmittedFile {
        pub path: String,
        pub additions: u64,
        pub deletions: u64,
    }

    pub struct DiffSlice {
        pub patch: String,
        pub truncated: bool,
        pub next_cursor: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pub omitted_file_stats: Vec<OmittedFile>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub withheld_files_readable: Option<bool>,
    }

    pub struct FileContents {
        pub old_contents: String,
        pub new_contents: String,
    }

    pub struct FileViewed {
        pub path: String,
        pub state: ViewedState,
    }

    pub struct FilesViewed {
        pub files: Vec<FileViewed>,
        pub truncated: bool,
    }

    pub struct FileViewedChange {
        pub path: String,
        pub viewed: bool,
    }

    pub struct Reviewer {
        pub id: String,
        pub kind: String,
        pub login: String,
        pub name: Option<String>,
        pub avatar_url: Option<String>,
        pub is_requested: bool,
    }

    pub struct ReviewerCandidates {
        pub candidates: Vec<Reviewer>,
        pub truncated: bool,
    }

    pub struct ReviewerRequest {
        pub id: String,
        pub kind: Option<ReviewerKind>,
    }

    pub struct LabelCandidate {
        pub name: String,
        pub color: Option<String>,
        pub description: Option<String>,
        pub is_applied: bool,
    }

    pub struct LabelCandidates {
        pub candidates: Vec<LabelCandidate>,
        pub truncated: bool,
    }

    pub struct ReferenceCandidate {
        pub reference: String,
        pub kind: String,
        pub number: u64,
        pub title: String,
        pub state: String,
    }

    pub struct Preview {
        pub project_id: String,
        pub repository: String,
        pub number: u64,
        pub title: String,
        pub url: String,
        pub author: Option<Actor>,
        pub state: State,
        pub is_draft: bool,
        pub created_at: String,
    }

    pub struct CheckReference {
        pub name: String,
        pub url: Option<String>,
    }

    pub struct CheckLog {
        pub name: String,
        pub url: Option<String>,
        pub log: Option<String>,
        pub truncated: bool,
        pub detail: Option<String>,
    }

    pub struct CheckRerun {
        pub name: String,
        pub rerun: bool,
        pub detail: Option<String>,
    }

    pub struct Artifact {
        pub number: u64,
        pub name: String,
        pub author: Option<String>,
        pub commit_sha: Option<String>,
        #[serde(rename = "type")]
        pub kind: String,
        pub updated_at: String,
        pub body: String,
        pub truncated: bool,
        pub markdown: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub html: Option<String>,
    }

    pub struct Artifacts {
        pub items: Vec<Artifact>,
        pub has_next_page: bool,
    }

    /// Where a new inline comment goes, in terms of the diff.
    pub struct ReviewCommentDraft {
        pub path: String,
        pub body: String,
        pub position: ReviewPosition,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub start_position: Option<ReviewPosition>,
    }

    pub struct ReviewPosition {
        pub kind: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub side: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub old_line: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub new_line: Option<u64>,
    }

    pub struct ListFilters {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub draft: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub review: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub checks: Option<ChecksState>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub author: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub labels: Option<Vec<Vec<String>>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub excluded_labels: Option<Vec<String>>,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub truncated: bool,
}
