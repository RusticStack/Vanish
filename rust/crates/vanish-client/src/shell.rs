//! The chat list of one server: its rows and projects, kept current from the shell stream.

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
    base: Threads,
    /// False until a snapshot (or the cache) gave the rows a sequence to resume from.
    pub held: bool,
    /// When the server last said something about the rows, in milliseconds.
    pub current_at: i64,
    /// The server that wrote the rows loaded from disk, until a live one confirms them.
    pub cached_identity: Option<(String, Option<i64>)>,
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
    pub fn base(&self) -> &Threads {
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
        self.base = base;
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
        let mut threads = self.base.clone();
        for update in &self.pending {
            if let Some(row) = threads.get_mut(&*update.thread) {
                update.apply(row);
            }
        }
        self.view.threads = Arc::new(threads);
    }

    /// Recomputes one shown row from the server's row and the pending changes.
    fn refresh(&mut self, id: &Id, changes: &mut ServerChanges) {
        let view = Arc::make_mut(&mut self.view.threads);
        let Some(row) = self.base.get(id) else {
            if view.shift_remove(id).is_some() {
                changes.chat_removed(id);
            }
            return;
        };
        let mut row = row.clone();
        for update in self.pending.iter().filter(|update| update.thread == *id) {
            update.apply(&mut row);
        }
        match view.get_mut(id) {
            Some(shown) if **shown == *row => return,
            Some(shown) => *shown = row,
            None => {
                view.insert(id.clone(), row);
            }
        }
        changes.chat(id);
    }

    fn advance(&mut self, sequence: u64, changes: &mut ServerChanges) {
        self.view.sequence = sequence;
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
                        self.base.insert(id.clone(), Arc::new(item.thread));
                    } else {
                        self.base.shift_remove(&*id);
                    }
                    self.advance(item.sequence, changes);
                    self.refresh(&id, changes);
                }
            }
            Item::ThreadPatched(item) => {
                if item.sequence > self.view.sequence {
                    let id: Id = item.thread_id.as_str().into();
                    if matches!(item.location, Location::Active) {
                        let Some(patched) = self
                            .base
                            .get(&*id)
                            .and_then(|row| patch_thread(row, &item.patch))
                        else {
                            self.held = false;
                            return Applied::NeedSnapshot;
                        };
                        if let Some(patched) = patched {
                            self.base.insert(id.clone(), Arc::new(patched));
                        }
                    } else {
                        self.base.shift_remove(&*id);
                    }
                    self.advance(item.sequence, changes);
                    self.refresh(&id, changes);
                }
            }
            Item::ThreadRemoved(item) => {
                if item.sequence > self.view.sequence {
                    let id: Id = item.thread_id.as_str().into();
                    self.base.shift_remove(&*id);
                    self.advance(item.sequence, changes);
                    self.refresh(&id, changes);
                }
            }
        }
        Applied::Ok
    }

    fn enrich(&mut self, projects: &[ProjectShell], roots: &[String], changes: &mut ServerChanges) {
        for fresh in projects {
            if !roots.contains(&fresh.workspace_root) {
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

/// A newer row without a resolved repository keeps the one already known for the same folder.
fn retain_identity(previous: Option<&ProjectShell>, next: &mut ProjectShell) {
    if matches!(next.repository_identity, None | Some(None))
        && let Some(previous) = previous
        && previous.workspace_root == next.workspace_root
        && matches!(previous.repository_identity, Some(Some(_)))
    {
        next.repository_identity
            .clone_from(&previous.repository_identity);
    }
}

/// The row with the patch's fields over it; `Some(None)` when nothing differs, `None` when the
/// patched row cannot be read.
fn patch_thread(
    row: &ThreadShell,
    patch: &contracts::OrchestrationV2ThreadShellPatch,
) -> Option<Option<ThreadShell>> {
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
    if !changed {
        return Some(None);
    }
    serde_json::from_value(serde_json::Value::Object(fields))
        .ok()
        .map(Some)
}
