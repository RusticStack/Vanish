//! The chat list of one server: its rows and projects, kept current from the shell stream.

use std::collections::HashSet;
use std::sync::Arc;

use indexmap::IndexMap;
use vanish_contracts as contracts;
use vanish_contracts::DateTimeUtc;
use vanish_contracts::OrchestrationV2ShellStreamItem as Item;
use vanish_contracts::OrchestrationV2ShellStreamItemThreadUpdatedLocation as Location;

use crate::changes::ServerChanges;
use crate::optimistic::{PendingUpdate, ShellEdit};
use crate::{Id, SyncStatus};

pub type ThreadShell = contracts::OrchestrationV2ThreadShell;
pub type ProjectShell = contracts::OrchestrationProjectShell;
pub type Threads = IndexMap<Id, Arc<ThreadShell>>;
pub type Projects = IndexMap<Id, Arc<ProjectShell>>;

/// The list as a screen shows it.
#[derive(Debug, Clone, Default)]
pub struct ChatList {
    pub status: SyncStatus,
    /// A complete live report for this connection. Absent while offline or on an older server.
    pub agent_sessions: Option<Arc<Vec<contracts::AgentSession>>>,
    pub error: Option<String>,
    /// The server's event sequence the rows reflect.
    pub sequence: u64,
    /// Rows in the server's order, with changes not yet confirmed already shown.
    pub threads: Arc<Threads>,
    pub projects: Arc<Projects>,
}

/// What an item of the stream asks of its reader.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Applied {
    Ok,
    /// The rows held cannot take this item: ask for a new snapshot.
    NeedSnapshot,
}

#[derive(Debug, Default)]
pub(crate) struct ShellStore {
    /// `view.threads` is the server's rows with `pending` applied on top.
    pub view: ChatList,
    base: Arc<Threads>,
    /// False until a snapshot (or the cache) gave the rows a sequence to resume from.
    pub held: bool,
    /// When the server last said something about the rows, in milliseconds.
    pub current_at: i64,
    /// Version of the server that wrote the rows loaded from disk, until a live one confirms them.
    pub cached_version: Option<String>,
    pending: Vec<PendingUpdate>,
    next_token: u64,
}

impl ShellStore {
    pub fn set_status(&mut self, status: SyncStatus, changes: &mut ServerChanges) {
        if self.view.status != status {
            self.view.status = status;
            changes.list_status = true;
        }
    }

    pub fn set_error(&mut self, error: Option<String>, changes: &mut ServerChanges) {
        if self.view.error != error {
            self.view.error = error;
            changes.list_status = true;
        }
    }

    /// Takes rows kept from the last run.
    pub fn load(
        &mut self,
        sequence: u64,
        threads: Vec<ThreadShell>,
        projects: Vec<ProjectShell>,
        changes: &mut ServerChanges,
    ) {
        self.replace(sequence, threads, projects, changes);
        self.set_status(SyncStatus::Cached, changes);
    }

    /// The rows the server last sent, without unconfirmed changes.
    pub fn base(&self) -> &Arc<Threads> {
        &self.base
    }

    fn replace(
        &mut self,
        sequence: u64,
        threads: Vec<ThreadShell>,
        projects: Vec<ProjectShell>,
        changes: &mut ServerChanges,
    ) {
        let mut base = Threads::with_capacity(threads.len());
        for thread in threads {
            let id: Id = thread.id.as_str().into();
            let row = match self.base.get_key_value(&*id) {
                Some((_, held)) if **held == thread => held.clone(),
                _ => Arc::new(thread),
            };
            base.insert(id, row);
        }
        let mut next = Projects::with_capacity(projects.len());
        for mut project in projects {
            let id: Id = project.id.as_str().into();
            retain_identity(self.view.projects.get(&*id).map(Arc::as_ref), &mut project);
            next.insert(id, Arc::new(project));
        }
        self.base = Arc::new(base);
        self.view.projects = Arc::new(next);
        self.view.sequence = sequence;
        self.held = true;
        self.pending.retain(|update| update.shown_over(sequence));
        self.rebuild();
        changes.reset_chats();
        changes.projects = true;
        changes.list_status = true;
    }

    fn rebuild(&mut self) {
        if self.pending.is_empty() {
            self.view.threads = self.base.clone();
            return;
        }
        let mut threads = Threads::clone(&self.base);
        for update in &self.pending {
            if let Some(row) = threads.get_mut(&*update.thread) {
                update.apply(row);
            }
        }
        self.view.threads = Arc::new(threads);
    }

    /// Recomputes one shown row from the server's row and the pending changes.
    fn refresh(&mut self, id: &Id, changes: &mut ServerChanges) {
        let Some(base_row) = self.base.get(id) else {
            if self.view.threads.contains_key(id) {
                Arc::make_mut(&mut self.view.threads).shift_remove(id);
                changes.chat_removed(id);
            }
            return;
        };
        let has_pending = self.pending.iter().any(|update| update.thread == *id);
        let row = if has_pending {
            let mut row = base_row.clone();
            for update in self.pending.iter().filter(|update| update.thread == *id) {
                update.apply(&mut row);
            }
            if let Some(shown) = self.view.threads.get(id)
                && **shown == *row
            {
                return;
            }
            row
        } else {
            if let Some(shown) = self.view.threads.get(id)
                && (Arc::ptr_eq(shown, base_row) || **shown == **base_row)
            {
                return;
            }
            base_row.clone()
        };
        let view = Arc::make_mut(&mut self.view.threads);
        match view.get_mut(id) {
            Some(shown) => *shown = row,
            None => {
                view.insert(id.clone(), row);
            }
        }
        changes.chat(id);
    }

    fn advance(&mut self, sequence: u64, changes: &mut ServerChanges) {
        self.view.sequence = sequence;
        if self.pending.is_empty() {
            return;
        }
        let settled: Vec<Id> = self
            .pending
            .iter()
            .filter(|update| !update.shown_over(sequence))
            .map(|update| update.thread.clone())
            .collect();
        if settled.is_empty() {
            return;
        }
        self.pending.retain(|update| update.shown_over(sequence));
        for id in settled {
            self.refresh(&id, changes);
        }
    }

    /// Shows a change before the server answers. Returns the token that settles it.
    pub fn show(&mut self, thread: &Id, edit: ShellEdit, changes: &mut ServerChanges) -> u64 {
        self.show_since(thread, edit, crate::time::now(), changes)
    }

    /// Shows a change the user made at `at`.
    pub fn show_since(
        &mut self,
        thread: &Id,
        edit: ShellEdit,
        at: DateTimeUtc,
        changes: &mut ServerChanges,
    ) -> u64 {
        self.next_token += 1;
        let token = self.next_token;
        self.pending
            .push(PendingUpdate::new(token, thread.clone(), edit, at));
        self.refresh(thread, changes);
        token
    }

    /// The server took the command: keep showing the change until the rows include it.
    pub fn accept(&mut self, token: u64, sequence: u64, changes: &mut ServerChanges) {
        let Some(update) = self.pending.iter_mut().find(|update| update.token == token) else {
            return;
        };
        update.sequence = Some(sequence);
        let thread = update.thread.clone();
        if self.view.sequence >= sequence {
            self.pending.retain(|update| update.token != token);
        }
        self.refresh(&thread, changes);
    }

    /// The command failed: show the server's row again.
    pub fn revert(&mut self, token: u64, changes: &mut ServerChanges) {
        let Some(index) = self.pending.iter().position(|update| update.token == token) else {
            return;
        };
        let thread = self.pending.remove(index).thread;
        self.refresh(&thread, changes);
    }

    pub fn apply(&mut self, item: Item, changes: &mut ServerChanges) -> Applied {
        match item {
            Item::Snapshot(item) => {
                if let Some(roots) = item.resolved_repository_identity_roots {
                    self.enrich(&item.snapshot.projects, &roots, changes);
                } else {
                    let snapshot = item.snapshot;
                    self.replace(
                        snapshot.snapshot_sequence,
                        snapshot.threads,
                        snapshot.projects,
                        changes,
                    );
                }
            }
            Item::SnapshotRequired(_) => {
                self.held = false;
                return Applied::NeedSnapshot;
            }
            Item::Synchronized(item) => {
                if !self.held {
                    return Applied::NeedSnapshot;
                }
                if let Some(through) = item.through_sequence
                    && through > self.view.sequence
                {
                    self.advance(through, changes);
                }
                self.set_error(None, changes);
                self.set_status(SyncStatus::Live, changes);
            }
            Item::Cursor(item) => {
                if item.sequence > self.view.sequence {
                    self.advance(item.sequence, changes);
                }
            }
            Item::ProjectUpdated(item) => {
                if item.sequence > self.view.sequence {
                    let mut project = item.project;
                    let id: Id = project.id.as_str().into();
                    retain_identity(self.view.projects.get(&*id).map(Arc::as_ref), &mut project);
                    Arc::make_mut(&mut self.view.projects).insert(id, Arc::new(project));
                    changes.projects = true;
                    self.advance(item.sequence, changes);
                }
            }
            Item::ProjectRemoved(item) => {
                if item.sequence > self.view.sequence {
                    Arc::make_mut(&mut self.view.projects).shift_remove(item.project_id.as_str());
                    changes.projects = true;
                    self.advance(item.sequence, changes);
                }
            }
            Item::ThreadUpdated(item) => {
                if item.sequence > self.view.sequence {
                    let id: Id = item.thread.id.as_str().into();
                    if matches!(item.location, Location::Active) {
                        if !self
                            .base
                            .get(&*id)
                            .is_some_and(|held| **held == item.thread)
                        {
                            Arc::make_mut(&mut self.base).insert(id.clone(), Arc::new(item.thread));
                        }
                    } else {
                        Arc::make_mut(&mut self.base).shift_remove(&*id);
                    }
                    self.advance(item.sequence, changes);
                    self.refresh(&id, changes);
                }
            }
            Item::ThreadPatched(item) => {
                if item.sequence > self.view.sequence {
                    let id: Id = item.thread_id.as_str().into();
                    if matches!(item.location, Location::Active) {
                        let Some(row) = self.base.get(&*id) else {
                            self.held = false;
                            return Applied::NeedSnapshot;
                        };
                        if let Some(patched) = patch_thread(row, item.patch) {
                            Arc::make_mut(&mut self.base).insert(id.clone(), Arc::new(patched));
                        }
                    } else {
                        Arc::make_mut(&mut self.base).shift_remove(&*id);
                    }
                    self.advance(item.sequence, changes);
                    self.refresh(&id, changes);
                }
            }
            Item::ThreadRemoved(item) => {
                if item.sequence > self.view.sequence {
                    let id: Id = item.thread_id.as_str().into();
                    Arc::make_mut(&mut self.base).shift_remove(&*id);
                    self.advance(item.sequence, changes);
                    self.refresh(&id, changes);
                }
            }
        }
        Applied::Ok
    }

    fn enrich(&mut self, projects: &[ProjectShell], roots: &[String], changes: &mut ServerChanges) {
        let roots: HashSet<_> = roots.iter().map(String::as_str).collect();
        for fresh in projects {
            if !roots.contains(fresh.workspace_root.as_str()) {
                continue;
            }
            let Some(held) = self.view.projects.get(fresh.id.as_str()) else {
                continue;
            };
            if held.workspace_root == fresh.workspace_root
                && held.repository_identity != fresh.repository_identity
            {
                let mut next = ProjectShell::clone(held);
                next.repository_identity
                    .clone_from(&fresh.repository_identity);
                Arc::make_mut(&mut self.view.projects)
                    .insert(fresh.id.as_str().into(), Arc::new(next));
                changes.projects = true;
            }
        }
    }
}

/// A missing field is still pending. Explicit null means the remote was removed.
fn retain_identity(previous: Option<&ProjectShell>, next: &mut ProjectShell) {
    if next.repository_identity.is_none()
        && let Some(previous) = previous
        && previous.workspace_root == next.workspace_root
        && matches!(previous.repository_identity, Some(Some(_)))
    {
        next.repository_identity
            .clone_from(&previous.repository_identity);
    }
}

/// The row with the patch's fields over it; `None` when nothing differs.
fn patch_thread(
    row: &ThreadShell,
    patch: contracts::OrchestrationV2ThreadShellPatch,
) -> Option<ThreadShell> {
    let contracts::OrchestrationV2ThreadShellPatch {
        created_by,
        creation_source,
        project_id,
        title,
        provider_instance_id,
        model_selection,
        runtime_mode,
        interaction_mode,
        branch,
        worktree_path,
        linked_pull_request,
        pull_requests,
        branch_pull_request,
        lineage,
        forked_from,
        active_provider_thread_id,
        history_origin,
        delegated_from,
        launched_from,
        workflow_run,
        handoff,
        latest_run_id,
        latest_run_requested_at,
        latest_run_started_at,
        latest_run_completed_at,
        latest_run_stop_requested,
        latest_run_background_wake,
        latest_run_quiet,
        latest_run_permission_denied,
        active_run_id,
        activity_run_started_at,
        activity_run_status,
        blocked_on_thread_wait,
        handoff_blocked,
        status,
        last_error,
        last_error_class,
        last_error_code,
        usage_limit_reset_at,
        pending_runtime_request,
        latest_visible_message,
        latest_user_message_at,
        latest_user_authored_message_at,
        has_actionable_proposed_plan,
        pending_background_tasks,
        running_subagent_count,
        provider_instance_history,
        goal,
        item_count,
        visible_item_count,
        created_at,
        updated_at,
        archived_at,
        settled_override,
        settled_at,
        unsettled_at,
        snoozed_until,
        snoozed_at,
        snooze_news,
        limit_recovery,
        pinned_at,
        auto_settle_disabled_at,
        pin_order_key,
        active_order_key,
        active_order_at,
        group,
        last_visited_at,
        opens,
        title_regeneration,
        last_title_regeneration,
        deleted_at,
    } = patch;

    let mut out: Option<ThreadShell> = None;
    macro_rules! set {
        ($field:ident) => {
            if let Some(value) = $field
                && row.$field != value
            {
                out.get_or_insert_with(|| row.clone()).$field = value;
            }
        };
    }
    macro_rules! set_opt {
        ($field:ident) => {
            if let Some(value) = $field {
                let value = Some(value);
                if row.$field != value {
                    out.get_or_insert_with(|| row.clone()).$field = value;
                }
            }
        };
    }

    set!(created_by);
    set!(creation_source);
    set!(project_id);
    set!(title);
    set!(provider_instance_id);
    set!(model_selection);
    set!(runtime_mode);
    set!(interaction_mode);
    set!(branch);
    set!(worktree_path);
    set_opt!(linked_pull_request);
    set_opt!(pull_requests);
    set_opt!(branch_pull_request);
    set!(lineage);
    set!(forked_from);
    set!(active_provider_thread_id);
    set_opt!(history_origin);
    set_opt!(delegated_from);
    set_opt!(launched_from);
    set_opt!(workflow_run);
    set_opt!(handoff);
    set!(latest_run_id);
    set_opt!(latest_run_requested_at);
    set_opt!(latest_run_started_at);
    set_opt!(latest_run_completed_at);
    set_opt!(latest_run_stop_requested);
    set_opt!(latest_run_background_wake);
    set_opt!(latest_run_quiet);
    set_opt!(latest_run_permission_denied);
    set!(active_run_id);
    set_opt!(activity_run_started_at);
    set_opt!(activity_run_status);
    set_opt!(blocked_on_thread_wait);
    set_opt!(handoff_blocked);
    set!(status);
    set_opt!(last_error);
    set_opt!(last_error_class);
    set_opt!(last_error_code);
    set_opt!(usage_limit_reset_at);
    set!(pending_runtime_request);
    set!(latest_visible_message);
    set!(latest_user_message_at);
    set_opt!(latest_user_authored_message_at);
    set!(has_actionable_proposed_plan);
    set!(pending_background_tasks);
    set_opt!(running_subagent_count);
    set!(provider_instance_history);
    set_opt!(goal);
    set!(item_count);
    set!(visible_item_count);
    set!(created_at);
    set!(updated_at);
    set!(archived_at);
    set!(settled_override);
    set!(settled_at);
    set_opt!(unsettled_at);
    set_opt!(snoozed_until);
    set_opt!(snoozed_at);
    set_opt!(snooze_news);
    set_opt!(limit_recovery);
    set_opt!(pinned_at);
    set_opt!(auto_settle_disabled_at);
    set_opt!(pin_order_key);
    set_opt!(active_order_key);
    set_opt!(active_order_at);
    set_opt!(group);
    set_opt!(last_visited_at);
    set_opt!(opens);
    set_opt!(title_regeneration);
    set_opt!(last_title_regeneration);
    set!(deleted_at);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_resolved_root_still_in_use_can_lose_its_repository() {
        use crate::sidebar::sample::{home, with_projects};
        use serde_json::json;

        let known = json!({ "repositoryIdentity": {
            "canonicalKey": "github.com/acme/demo",
            "locator": { "source": "git-remote", "remoteName": "origin", "remoteUrl": "https://github.com/acme/demo" },
        } });
        let mut shell = ShellStore {
            view: with_projects(
                home(&[]),
                &[("a", known.clone()), ("b", known.clone()), ("c", known)],
            )
            .chats,
            ..ShellStore::default()
        };
        let fresh = with_projects(
            home(&[]),
            &[
                ("a", json!({})),
                ("b", json!({})),
                ("c", json!({"workspaceRoot": "/old/c"})),
            ],
        );
        let rows: Vec<_> = fresh
            .chats
            .projects
            .values()
            .map(|row| (**row).clone())
            .collect();
        let roots = ["/old/c".to_owned(), "/work/a".to_owned()];
        let mut changes = ServerChanges::default();
        shell.enrich(&rows, &roots, &mut changes);
        assert!(changes.projects);
        assert!(shell.view.projects["a"].repository_identity.is_none());
        assert!(shell.view.projects["b"].repository_identity.is_some());
        assert!(shell.view.projects["c"].repository_identity.is_some());
        changes.projects = false;
        shell.enrich(&rows, &roots, &mut changes);
        assert!(!changes.projects);

        let previous = &shell.view.projects["b"];
        let mut row = (*fresh.chats.projects["b"]).clone();
        retain_identity(Some(previous), &mut row);
        assert_eq!(row.repository_identity, previous.repository_identity);
        row.repository_identity = Some(None);
        retain_identity(Some(previous), &mut row);
        assert_eq!(row.repository_identity, Some(None));
    }

    fn patch_via_json(
        row: &ThreadShell,
        patch: &contracts::OrchestrationV2ThreadShellPatch,
    ) -> Option<ThreadShell> {
        let serde_json::Value::Object(mut fields) = serde_json::to_value(row).ok()? else {
            return None;
        };
        let serde_json::Value::Object(patch) = serde_json::to_value(patch).ok()? else {
            return None;
        };
        let mut changed = false;
        for (key, value) in patch {
            if fields.get(&key) != Some(&value) {
                fields.insert(key, value);
                changed = true;
            }
        }
        changed.then(|| serde_json::from_value(serde_json::Value::Object(fields)).ok())?
    }

    #[test]
    fn patch_thread_matches_json_merge() {
        let base: ThreadShell =
            contracts::json::from_str(include_str!("../tests/fixtures/thread-shell.json")).unwrap();
        let patches = [
            serde_json::json!({}),
            serde_json::json!({ "title": base.title }),
            serde_json::json!({ "title": "Renamed", "itemCount": base.item_count + 1 }),
            serde_json::json!({ "branch": null, "worktreePath": "C:\\work\\wt" }),
            serde_json::json!({ "linkedPullRequest": null, "pullRequests": [] }),
            serde_json::json!({ "forkedFrom": null, "handoffBlocked": true }),
            serde_json::json!({
                "status": "running",
                "latestRunBackgroundWake": true,
                "lastError": null,
                "runningSubagentCount": 2,
                "pinnedAt": "2026-12-23T12:00:00.000Z"
            }),
        ];
        for raw in patches {
            let patch: contracts::OrchestrationV2ThreadShellPatch =
                contracts::json::from_str(&raw.to_string()).unwrap();
            assert_eq!(
                patch_thread(&base, patch.clone()),
                patch_via_json(&base, &patch),
                "{raw}"
            );
        }
        let mut store = ShellStore::default();
        let mut changes = ServerChanges::default();
        store.load(1, vec![base.clone()], Vec::new(), &mut changes);
        let shared = store.view.threads.clone();
        let noop: contracts::OrchestrationV2ThreadShellPatch =
            contracts::json::from_str(&serde_json::json!({ "title": base.title }).to_string())
                .unwrap();
        let mut changes = ServerChanges::default();
        let applied = store.apply(
            Item::ThreadPatched(Box::new(
                contracts::OrchestrationV2ShellStreamItemThreadPatched {
                    kind: contracts::lit::ThreadPatched,
                    sequence: 2,
                    location: Location::Active,
                    thread_id: base.id.clone(),
                    patch: noop,
                },
            )),
            &mut changes,
        );
        assert_eq!(applied, Applied::Ok);
        assert!(Arc::ptr_eq(&shared, &store.view.threads));
        assert!(changes.chats.is_empty());
    }
}
