//! Dragging a row to another place: where it may land and what that asks the servers.
//!
//! A place in Pinned or Active is an order key on the thread. A drop writes the dragged thread's
//! key, and those of others only when their keys leave no room.

mod landing;
mod plan;

use std::collections::HashSet;
use std::sync::Arc;

use crate::contracts::{
    ProjectId, ThreadId, ThreadWorkspaceDestination as Destination,
    ThreadWorkspaceDestinationProject as ToProject, ThreadsMoveWorkspaceInput, lit,
};
use crate::{Id, ServerSnapshot};

use super::act::Plan;
use super::model::{Folders, List, ListOptions, ProjectKey, ProjectOrder, Section};
use super::projects::Directory;
use super::sections::Sections;
use super::world::World;

/// The heading of Pinned. The screen shows it only while a row is dragged.
pub const PINNED_LABEL: &str = "label:pinned";
/// The heading of Active. The screen shows it only while a row is dragged.
pub const ACTIVE_LABEL: &str = "label:active";

/// A drag as the screen sees it. Rows go by their [`super::Row::key`]; the two labels count as
/// rows too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drag<'a> {
    /// A thread or a group.
    pub dragged: &'a str,
    pub over: &'a str,
    /// The pointer is in the lower half of the row.
    pub lower: bool,
}

/// Where a drop would put the dragged row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// `Pinned`, `Active` or `Settled`.
    pub section: Section,
    /// The visible row that would follow; None at the end of the section.
    pub before: Option<Arc<str>>,
    /// The group it would be in.
    pub group: Option<Arc<str>>,
    pub verb: Verb,
}

/// What a move to another section does to a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Verb {
    /// It stays in its section.
    #[default]
    None,
    Pin,
    Unpin,
    Settle,
    Unsettle,
    Wake,
}

impl Verb {
    fn new(from: Section, to: Section) -> Self {
        match (from, to) {
            _ if from == to => Self::None,
            (_, Section::Pinned) => Self::Pin,
            (_, Section::Settled) => Self::Settle,
            (Section::Pinned, _) => Self::Unpin,
            (Section::Settled, _) => Self::Unsettle,
            _ => Self::Wake,
        }
    }
}

/// Where a drop would land; None where it would change nothing or is not possible.
///
/// `list` is the one on screen, made with `options`. A list with folders has no places to drag a
/// thread to, only projects: see [`project`].
#[must_use]
pub fn target(
    servers: &[ServerSnapshot],
    options: &ListOptions,
    list: &List,
    drag: Drag,
) -> Option<Target> {
    resolve(servers, options, list, drag).map(|(target, _)| target)
}

/// What a drop does. Nothing where [`target`] is None.
#[must_use]
pub fn commands(
    servers: &[ServerSnapshot],
    options: &ListOptions,
    list: &List,
    drag: Drag,
) -> Plan {
    resolve(servers, options, list, drag)
        .map(|(_, plan)| plan)
        .unwrap_or_default()
}

fn resolve(
    servers: &[ServerSnapshot],
    options: &ListOptions,
    list: &List,
    drag: Drag,
) -> Option<(Target, Plan)> {
    if options.folders.is_some() {
        return None;
    }
    let world = World::new(servers);
    let items = landing::items(&world, list);
    let landing = landing::landing(&items, drag)?;
    let directory = Directory::new(servers, &options.hidden_servers, &options.grouping);
    let scope = directory.scope(&options.scope, &options.grouping);
    let sections = Sections::new(&world, &directory, scope.as_ref(), options);
    let commands = plan::plan(&world, options, list, &items, &landing, &sections.grouped)?;
    let target = Target {
        section: landing.section,
        before: landing.next.clone(),
        group: landing.group.map(Into::into),
        verb: Verb::new(landing.from, landing.section),
    };
    // Each key is made for the order the ones before it give.
    let mut plan = Plan {
        in_order: true,
        ..Plan::default()
    };
    for (thread, command) in commands {
        plan.add(
            &world.key(thread),
            &world.threads[thread],
            options.now,
            command,
        );
    }
    Some((target, plan))
}

/// What [`ThreadsMoveWorkspace`](crate::contracts::methods::ThreadsMoveWorkspace) takes to move a
/// thread to a project. The conversation goes along, files stay in their folder. None when one of
/// the ids is not an id.
#[must_use]
pub fn move_to(thread: &Id, project: &Id) -> Option<ThreadsMoveWorkspaceInput> {
    Some(ThreadsMoveWorkspaceInput {
        thread_id: ThreadId::new(&**thread).ok()?,
        target: Destination::Project(ToProject {
            r#type: lit::Project,
            project_id: ProjectId::new(&**project).ok()?,
        }),
    })
}

/// The manual order of projects after a folder was dropped on another: `Folders::manual` from
/// then on. None where it cannot go: pinned, open and archived projects do not mix.
///
/// `dragged` and `over` are row keys of folders.
#[must_use]
pub fn folder(
    servers: &[ServerSnapshot],
    options: &ListOptions,
    drag: Drag,
) -> Option<Vec<ProjectKey>> {
    let Folders { order, manual, .. } = options.folders.as_ref()?;
    if *order != ProjectOrder::Manual {
        return None;
    }
    let world = World::new(servers);
    let directory = Directory::new(servers, &options.hidden_servers, &options.grouping);
    let mut groups = directory.ordered(&world, ProjectOrder::Manual, manual);
    let place = |row: &str| {
        let key = row.strip_prefix("folder:")?;
        groups
            .iter()
            .position(|group| *directory.groups[*group].key == *key)
    };
    let (from, over) = (place(drag.dragged)?, place(drag.over)?);
    let kind = |at: usize| {
        let group = &directory.groups[groups[at]];
        (group.archived, group.pinned && !group.archived)
    };
    if from == over || kind(from) != kind(over) {
        return None;
    }
    let to = over + usize::from(drag.lower) - usize::from(from < over);
    if to == from {
        return None;
    }
    let group = groups.remove(from);
    groups.insert(to, group);
    let ordered: Vec<ProjectKey> = (groups.iter())
        .map(|group| directory.groups[*group].key.clone())
        .collect();
    // Projects that are not loaded keep their places among the others.
    let loaded: HashSet<&ProjectKey> = ordered.iter().collect();
    let mut seen = HashSet::new();
    let mut next = ordered.iter();
    let mut result: Vec<ProjectKey> = Vec::with_capacity(ordered.len());
    for key in manual.iter().filter(|key| seen.insert(*key)) {
        if loaded.contains(key) {
            result.extend(next.next().cloned());
        } else {
            result.push(key.clone());
        }
    }
    result.extend(next.cloned());
    Some(result)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::sample::{HOUR, NOW, at, chat, home, with_config, with_projects};
    use super::super::{ProjectGrouping, RowBody, build};
    use super::*;
    use crate::ThreadCommand;

    fn servers() -> [ServerSnapshot; 1] {
        let server = home(&[("thread", json!({ "projectId": "a" }))]);
        let projects = [
            ("a", json!({})),
            ("b", json!({})),
            ("c", json!({})),
            ("top", json!({ "pinnedAt": at(-HOUR) })),
        ];
        [with_projects(server, &projects)]
    }

    /// The key of a project as folders carry it.
    fn key(project: &str) -> ProjectKey {
        let entries = super::super::projects(
            &servers(),
            &ProjectGrouping::default(),
            ProjectOrder::Updated,
            &[],
        );
        let entry = entries.into_iter().find(|entry| &*entry.title == project);
        entry.unwrap().key
    }

    #[test]
    fn a_dropped_folder_keeps_the_places_of_projects_that_are_not_loaded() {
        let manual: Vec<ProjectKey> =
            vec![key("top"), key("a"), "elsewhere".into(), key("b"), key("c")];
        let options = ListOptions {
            now: NOW,
            folders: Some(Folders {
                order: ProjectOrder::Manual,
                manual,
                ..Folders::default()
            }),
            ..ListOptions::default()
        };
        let drop = |dragged: &str, over: &str, lower: bool| {
            let row = |project| format!("folder:{}", key(project));
            let (dragged, over) = (row(dragged), row(over));
            let drag = Drag {
                dragged: &dragged,
                over: &over,
                lower,
            };
            folder(&servers(), &options, drag)
        };
        let order = drop("c", "a", false).unwrap();
        let expected = [key("top"), key("c"), "elsewhere".into(), key("a"), key("b")];
        assert_eq!(order, expected);
        assert_eq!(drop("a", "b", false), None, "it is there already");
        assert_eq!(drop("a", "top", false), None, "pinned ones stay on top");
    }

    #[test]
    fn a_drop_is_taken_back_like_the_action_it_stands_for() {
        let threads = home(&[
            (
                "pinned",
                json!({ "pinnedAt": at(-HOUR), "pinOrderKey": "h" }),
            ),
            ("open", json!({})),
            (
                "woke",
                json!({ "snoozedAt": at(-HOUR), "snoozedUntil": at(-60_000) }),
            ),
            (
                "settled",
                json!({ "settledOverride": "settled", "settledAt": at(-HOUR) }),
            ),
        ]);
        let servers = [with_config(threads, |_| {})];
        let options = ListOptions {
            now: NOW,
            ..ListOptions::default()
        };
        let list = build(&servers, &options);
        let drop = |thread: &str, over: &str| {
            let is_dragged =
                |body: &RowBody| matches!(body, RowBody::Thread(row) if row.chat == chat(thread));
            let row = list.rows.iter().find(|row| is_dragged(&row.body)).unwrap();
            let drag = Drag {
                dragged: &row.key,
                over,
                lower: true,
            };
            commands(&servers, &options, &list, drag)
        };

        let plan = drop("woke", "shelf:settled");
        let visit = ThreadCommand::Visit {
            visited_at: at(-60_000),
            opened: false,
        };
        let unsettle = ThreadCommand::Unsettle {
            restore_unsettled_at: Some(None),
        };
        assert_eq!(
            plan.commands,
            [(chat("woke"), ThreadCommand::Settle), (chat("woke"), visit)]
        );
        assert_eq!(plan.undo, [(chat("woke"), unsettle)]);

        let plan = drop("pinned", ACTIVE_LABEL);
        let pin = ThreadCommand::Pin {
            order_key: Some("h".to_owned()),
        };
        assert_eq!(plan.commands[0], (chat("pinned"), ThreadCommand::Unpin));
        assert!(plan.in_order);
        assert_eq!(plan.undo, [(chat("pinned"), pin)]);

        let plan = drop("open", PINNED_LABEL);
        assert!(matches!(
            plan.commands[..],
            [(_, ThreadCommand::Pin { order_key: Some(_) })]
        ));
        assert!(plan.undo.is_empty());
    }

    #[test]
    fn a_thread_and_a_project_make_a_move() {
        assert!(move_to(&"thread".into(), &"b".into()).is_some());
    }
}
