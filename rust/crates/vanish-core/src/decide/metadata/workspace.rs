//! Moves of a thread to another folder or project.

use vanish_contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ThreadHandoff,
    ProjectId,
};

use crate::decide::PlanBuilder;
use crate::decide::thread_change::Change;
use crate::model::Error;
use crate::store::reads;

pub(super) struct Destination<'c> {
    pub project_id: &'c ProjectId,
    pub worktree_path: Option<&'c str>,
    pub expected_project_id: &'c ProjectId,
    pub expected_worktree_path: Option<&'c str>,
}

/// `thread.workspace.move`. The sessions end also when the paths stay: a repaired project folder
/// keeps them, but a session still runs in the old folder.
pub(super) fn move_to(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    to: &Destination<'_>,
) -> Result<(), Error> {
    let decision = plan.decision();
    let thread = &change.thread;
    change.ensure_not_moved()?;
    if thread.project_id != *to.expected_project_id
        || thread.worktree_path.as_deref() != to.expected_worktree_path
    {
        return Err(change.refuse("The thread's workspace changed. Try again."));
    }
    if thread.lineage.side_chat == Some(true) && thread.project_id != *to.project_id {
        return Err(change.refuse("Side chats cannot change projects."));
    }
    if thread.archived_at.is_some()
        || thread.lineage.relationship_to_parent == Some(Relationship::Subagent)
    {
        return Err(change
            .refuse("Only active threads outside a subagent session can change workspace."));
    }
    if matches!(thread.handoff, Some(OrchestrationV2ThreadHandoff::Pending(_))) {
        return Err(
            change.refuse("Cancel the current machine move before changing workspace.")
        );
    }
    if decision.context.worktree_setup_held || change.has_unfinished_work(plan)? {
        return Err(
            change.refuse("Finish or stop the thread's current work before moving it.")
        );
    }
    if reads::has_unsettled_checkpoint_capture(decision.view.conn(), &change.thread_id)? {
        return Err(change.refuse(
            "This thread is still saving a checkpoint. Try again after it finishes.",
        ));
    }
    let project = decision
        .view
        .project(to.project_id)?
        .filter(|project| project.deleted_at.is_none() && project.archived_at.is_none())
        .ok_or_else(|| change.refuse("The destination project is unavailable."))?;
    let cwd = to.worktree_path.unwrap_or(&project.workspace_root);
    if decision.facts.missing_directories.contains(cwd) {
        return Err(change.refuse(format!("The destination directory is unavailable: {cwd}")));
    }
    let sessions = change.live_sessions(plan)?;
    change.ensure_no_background_work(plan, &sessions)?;
    let mut updated = (**thread).clone();
    updated.project_id = to.project_id.clone();
    updated.worktree_path = to.worktree_path.map(str::to_owned);
    if updated.project_id != thread.project_id || updated.worktree_path != thread.worktree_path {
        updated.branch = None;
        updated.branch_pull_request = Some(None);
        updated.updated_at = decision.now;
    }
    change.commit(plan, ThreadEvent::ThreadMetadataUpdated, updated)?;
    change.detach(plan, &sessions, "Workspace changed.", false)
}

/// `thread.project.adopt-folder`: the folder the thread works in became a project of its own.
pub(super) fn adopt_folder(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    project_id: &ProjectId,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let thread = &change.thread;
    if thread.lineage.side_chat == Some(true) {
        return Err(change.refuse_thread("is a side chat and cannot change projects."));
    }
    if change.has_unfinished_work(plan)? {
        return Err(change.refuse_thread("still has work in progress. Finish or stop it first."));
    }
    let target = view
        .project(project_id)?
        .filter(|project| project.deleted_at.is_none())
        .ok_or_else(|| {
            change.refuse_thread(&format!("cannot move to missing project {project_id}."))
        })?;
    // The thread lands in the project's root, so the move must not change where it works.
    let cwd = match &thread.worktree_path {
        Some(path) => Some(path.clone()),
        None => view
            .project(&thread.project_id)?
            .map(|project| project.workspace_root),
    };
    if cwd.as_ref() != Some(&target.workspace_root) {
        return Err(
            change.refuse_thread(&format!("does not work in {}.", target.workspace_root))
        );
    }
    let mut updated = (**thread).clone();
    updated.project_id = project_id.clone();
    updated.worktree_path = None;
    updated.updated_at = plan.decision().now;
    change.commit(plan, ThreadEvent::ThreadMetadataUpdated, updated)
}
