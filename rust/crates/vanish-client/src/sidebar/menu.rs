//! What the menu of a thread, or of several selected ones, offers.

use std::collections::HashMap;

use crate::contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2ThreadHandoff as Handoff, ThreadGroup, UNTIL_PULL_REQUEST_CHANGES,
};
use crate::{ChatKey, ServerSnapshot, ThreadShell};

use super::collate;
use super::model::Millis;
use super::projects::normalize_path;
use super::thread::Thread;
use super::world::World;

/// The state of the chosen threads. The counts say how many of them each action is for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Menu {
    pub count: u32,
    pub pinned: u32,
    /// "Un-settle" is for these, "Settle" for the others. A snoozed thread can be among them.
    pub settled: u32,
    pub snoozed: u32,
    /// All of them can be snoozed now.
    pub can_snooze: bool,
    /// The time to snooze them until so that each sleeps until one of its pull requests changes.
    /// None when one of them has none that can.
    pub until_pull_request: Option<Millis>,
    /// A run holds these: they can be neither archived nor moved.
    pub running: u32,
    pub can_mark_unread: u32,
    /// The server is writing a title for these.
    pub retitling: u32,
    pub grouped: u32,
    /// The agents of these watch a pull request, which ends when they are settled or archived.
    pub watching: u32,
    /// The groups they can join, by name. None while a server has groups off.
    pub groups: Option<Vec<GroupChoice>>,
    /// What only a single thread has.
    pub single: Option<Single>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupChoice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Single {
    pub title: String,
    pub branch: Option<String>,
    /// The folder it works in.
    pub path: Option<String>,
    /// Its worktree, when it works in one.
    pub worktree: Option<String>,
    /// The server settles it on its own after a while.
    pub auto_settles: bool,
    /// It can move to another project once nothing runs.
    pub can_move: bool,
    /// It can go on on another computer once nothing runs, and there is one.
    pub can_move_away: bool,
    /// Only servers with scheduled moves can bind a choice to this exact turn.
    pub move_after_run: Option<String>,
    /// Only a single, idle, resumable session on a live server.
    pub release_after_run: Option<String>,
    /// A chat without a project whose own folder can become one, once nothing runs.
    pub can_become_project: bool,
}

/// The menu for some threads. Threads that are gone are left out; None when all are.
#[must_use]
pub fn menu(servers: &[ServerSnapshot], chats: &[ChatKey], now: Millis) -> Option<Menu> {
    let world = World::new(servers);
    let threads: Vec<&Thread> = chats
        .iter()
        .filter_map(|chat| world.find(chat))
        .map(|index| &world.threads[index])
        .collect();
    let first = threads.first()?;
    let count = |is: &dyn Fn(&Thread) -> bool| {
        let count = threads.iter().filter(|thread| is(thread)).count();
        u32::try_from(count).unwrap_or(u32::MAX)
    };
    let has_groups = threads.iter().all(|thread| {
        let config = servers[thread.server].config.as_ref();
        config.is_some_and(|config| config.settings.thread_groups_enabled)
    });
    let can_wait = |thread: &&Thread| {
        let config = servers[thread.server].config.as_ref();
        config.is_some_and(|config| config.environment.capabilities.pull_request_snooze)
            && thread.can_wait_for_pull_request()
    };
    Some(Menu {
        count: count(&|_| true),
        pinned: count(&|thread| thread.is_pinned()),
        settled: count(&|thread| thread.is_settled()),
        snoozed: count(&|thread| thread.is_snoozed(now)),
        can_snooze: threads.iter().all(|thread| thread.can_snooze(now).0),
        until_pull_request: (threads.iter().all(can_wait)).then_some(UNTIL_PULL_REQUEST_CHANGES),
        running: count(&|thread| !thread.can_archive()),
        can_mark_unread: count(&|thread| thread.can_mark_unread() && thread.can_archive()),
        retitling: count(&|thread| thread.is_retitling()),
        grouped: count(&|thread| thread.group.is_some()),
        watching: count(&|thread| thread.watches()),
        groups: has_groups.then(|| {
            joinable_groups(&world)
                .into_iter()
                .filter(|group| {
                    let is_in =
                        |thread: &&Thread| thread.group.is_some_and(|own| own.id == group.id);
                    !threads.iter().all(is_in)
                })
                .map(|group| GroupChoice {
                    id: group.id.clone(),
                    name: group.name.clone(),
                })
                .collect()
        }),
        single: (threads.len() == 1).then(|| single(servers, first)),
    })
}

fn single(servers: &[ServerSnapshot], thread: &Thread) -> Single {
    let shell = thread.shell;
    let server = &servers[thread.server];
    let project = server.chats.projects.get(shell.project_id.as_str());
    let root = project.map(|project| project.workspace_root.as_str());
    let is_scratch = root.is_some_and(|root| is_scratch(server, root));
    let movable = servers.len() > 1 && shell.archived_at.is_none() && can_change_project(thread);
    let schedules = server
        .config
        .as_ref()
        .is_some_and(|config| config.environment.capabilities.scheduled_handoff);
    Single {
        title: shell.title.clone(),
        branch: shell.branch.clone(),
        path: shell.worktree_path.as_deref().or(root).map(str::to_owned),
        worktree: shell.worktree_path.clone(),
        auto_settles: thread.auto_settles(),
        can_move: can_change_project(thread),
        can_move_away: movable && shell.handoff_blocked.is_none() && shell.active_run_id.is_none(),
        release_after_run: super::agent::release_input(server, shell)
            .map(|input| input.latest_run_id.to_string()),
        move_after_run: shell
            .active_run_id
            .as_ref()
            .filter(|_| movable && schedules && shell.latest_run_stop_requested != Some(true))
            .map(ToString::to_string),
        can_become_project: !thread.is_side_chat() && is_scratch && shell.worktree_path.is_some(),
    }
}

/// Whether a folder is the one for threads without a project.
#[must_use]
pub fn is_scratch(server: &ServerSnapshot, folder: &str) -> bool {
    let config = server.config.as_ref();
    config
        .and_then(|config| config.scratch_workspace_root.as_deref())
        .map(normalize_path)
        .is_some_and(|scratch| !scratch.is_empty() && normalize_path(folder) == scratch)
}

/// Whether a thread can be given another folder: it is no agent of another one, not archived, and
/// not moving to another server.
#[must_use]
pub fn can_change_folder(shell: &ThreadShell) -> bool {
    shell.lineage.relationship_to_parent != Some(Relationship::Subagent)
        && shell.archived_at.is_none()
        && matches!(shell.handoff, None | Some(Handoff::Failed(_)))
}

/// Whether a thread can move to another project: it lists on its own and is not moving to
/// another server.
pub(crate) fn can_change_project(thread: &Thread) -> bool {
    !thread.is_side_chat()
        && !thread.is_subagent()
        && matches!(thread.shell.handoff, None | Some(Handoff::Failed(_)))
}

/// One entry per group with an unsettled thread, by name. A group whose threads are all settled
/// has to be reopened before others can join it.
pub(crate) fn joinable_groups<'a>(world: &World<'a>) -> Vec<&'a ThreadGroup> {
    let mut places: HashMap<&str, usize> = HashMap::new();
    let mut groups: Vec<(&ThreadGroup, bool)> = Vec::new();
    for (_, thread) in world.listed(|_| true) {
        let Some(group) = thread.group else { continue };
        let place = *places.entry(&group.id).or_insert_with(|| {
            groups.push((group, false));
            groups.len() - 1
        });
        let (shown, is_open) = &mut groups[place];
        // A member may lack the icon the others have.
        if shown.icon.is_none() && group.icon.is_some() {
            *shown = group;
        }
        *is_open |= !thread.is_settled();
    }
    let mut groups: Vec<&ThreadGroup> = groups
        .into_iter()
        .filter_map(|(group, is_open)| is_open.then_some(group))
        .collect();
    groups.sort_by(|left, right| collate::compare(&left.name, &right.name));
    groups
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ServerKey;
    use crate::sidebar::sample::{NOW, chat, home, with_config};

    #[test]
    fn only_a_capable_owner_can_schedule_a_running_turn() {
        let single = |fields, capability: bool| {
            let server = with_config(home(&[("a", fields)]), |config| {
                if capability {
                    config["environment"]["capabilities"]["scheduledHandoff"] = json!(true);
                }
            });
            let mut other = home(&[]);
            other.key = ServerKey::new("other");
            menu(&[server, other], &[chat("a")], NOW)
                .unwrap()
                .single
                .unwrap()
        };
        let running =
            json!({"activeRunId": "run-one", "status": "running", "handoffBlocked": true});
        let old = single(running.clone(), false);
        assert!(old.move_after_run.is_none());
        assert!(!old.can_move_away);
        assert!(single(json!({}), false).can_move_away);
        let new = single(running.clone(), true);
        assert_eq!(new.move_after_run.as_deref(), Some("run-one"));
        assert!(!new.can_move_away);
        let mut stopping = running;
        stopping["latestRunStopRequested"] = json!(true);
        assert!(single(stopping, true).move_after_run.is_none());
    }
}
