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
use super::model::{Folders, List, ListOptions, ProjectKey, Row, RowBody, Section};
use super::projects::{Directory, NO_PROJECT};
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
    /// The visible row that would follow; None at the end of the section.
    pub before: Option<Arc<str>>,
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
/// `list` is the one on screen, made with `options`. Projects order their threads by time, only
/// pinned ones have places, in their workspace. All others are one place: `before` is then the
/// project the thread goes back to. To another project a thread goes with [`move_to`].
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
    let has_folders = options.folders.is_some();
    let world = World::new(servers);
    let mut items = landing::items(&world, list);
    let mut drag = drag;
    if has_folders {
        // Nothing stands above the projects.
        if drag.over == PINNED_LABEL {
            return None;
        }
        // Pinned threads have an order in their workspace, the others go by time.
        let place = place_of(list, drag.dragged);
        items.retain(|item| {
            let in_place = |row: &&Arc<str>| place.iter().any(|own| own.key == **row);
            item.is_row(drag.dragged)
                || !item.is_in(Section::Active)
                    && (!item.is_in(Section::Pinned)
                        || item.key().is_some_and(|key| in_place(&key)))
        });
        let is_beside = items.iter().any(|item| item.is_row(drag.over));
        let over = list.rows.iter().find(|row| *row.key == *drag.over);
        if !is_beside && over.is_some_and(|row| is_in_folders(&row.body)) {
            drag.over = ACTIVE_LABEL;
            drag.lower = true;
        }
    }
    let landing = landing::landing(&items, drag)?;
    let directory = Directory::new(servers, &options.hidden_servers, &options.grouping);
    let scope = directory.scope(&options.scope, &options.grouping);
    let sections = Sections::new(&world, &directory, scope.as_ref(), options);
    let commands = plan::plan(&world, options, list, &items, &landing, &sections.grouped)?;
    let before = if has_folders && landing.section == Section::Active {
        let project = landing.thread.and_then(|index| {
            let project = &directory.groups[directory.group_of(&world.threads[index])?];
            Some(&*project.key)
        });
        folder_row(list, project.unwrap_or(NO_PROJECT))
    } else {
        landing.next.clone()
    };
    let target = Target {
        before,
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

/// Whether a row stands for a project or for something in one.
fn is_in_folders(body: &RowBody) -> bool {
    let is_listed = |section| matches!(section, Section::Pinned | Section::Active);
    match body {
        RowBody::Folder(_) | RowBody::Workspace(_) | RowBody::Fold(_) => true,
        RowBody::Thread(thread) => is_listed(thread.section),
        RowBody::Group(group) => is_listed(group.section),
        RowBody::More(more) => more.place.is_some(),
        RowBody::Draft(_) | RowBody::Divider | RowBody::Projects | RowBody::Shelf(_) => false,
    }
}

/// The rows of the workspace, or of the project without workspaces, that lists a row. Empty for a
/// row of a shelf.
fn place_of<'l>(list: &'l List, row: &str) -> &'l [Row] {
    let is_heading = |row: &Row| {
        matches!(
            row.body,
            RowBody::Folder(_) | RowBody::Workspace(_) | RowBody::Shelf(_)
        )
    };
    let Some(at) = list.rows.iter().position(|other| *other.key == *row) else {
        return &[];
    };
    let Some(first) = list.rows[..=at].iter().rposition(is_heading) else {
        return &[];
    };
    if matches!(list.rows[first].body, RowBody::Shelf(_)) {
        return &[];
    }
    let rest = &list.rows[first..];
    let end = rest
        .iter()
        .skip(1)
        .position(is_heading)
        .map_or(rest.len(), |at| at + 1);
    &rest[..end]
}

/// The order of the workspaces after one was dropped on another: `Folders::workspaces` from then
/// on. None where it cannot go: a workspace stays in its project, below the one that started it,
/// and the project's own folder and those with a pinned thread stay first.
///
/// `dragged` and `over` are row keys of workspaces in `list`, which was made with `options`.
#[must_use]
pub fn workspace(options: &ListOptions, list: &List, drag: Drag) -> Option<Vec<Arc<str>>> {
    let arranged = &options.folders.as_ref()?.workspaces;
    let row = |key: &str| list.rows.iter().position(|row| *row.key == *key);
    let (from, over) = (row(drag.dragged)?, row(drag.over)?);
    // What it can change places with.
    let kind = |row: &Row| match &row.body {
        RowBody::Workspace(it) => Some((row.depth, it.primary, it.pinned, it.project.clone())),
        _ => None,
    };
    let own = kind(&list.rows[from])?;
    let is_end = |row: &&Row| match &row.body {
        RowBody::Workspace(_) => row.depth < own.0,
        RowBody::Folder(_) | RowBody::Shelf(_) => true,
        _ => false,
    };
    let start = list.rows[..from]
        .iter()
        .rposition(|row| is_end(&row))
        .map_or(0, |at| at + 1);
    let rest = list.rows[start..].iter().take_while(|row| !is_end(row));
    let beside: Vec<&Row> = rest
        .filter(|row| kind(row).as_ref() == Some(&own))
        .collect();
    let place = |at: usize| beside.iter().position(|row| row.key == list.rows[at].key);
    let (from, over) = (place(from)?, place(over)?);
    let to = (over + usize::from(drag.lower)).checked_sub(usize::from(from < over))?;
    if own.1 || from == over || from == to {
        return None;
    }
    let mut order: Vec<Arc<str>> = (beside.iter())
        .filter_map(|row| match &row.body {
            RowBody::Workspace(it) => Some(it.workspace.clone()),
            _ => None,
        })
        .collect();
    let moved = order.remove(from);
    order.insert(to, moved);
    let mut result: Vec<Arc<str>> = (arranged.iter())
        .filter(|key| !order.contains(key))
        .cloned()
        .collect();
    result.append(&mut order);
    Some(result)
}

fn folder_row(list: &List, project: &str) -> Option<Arc<str>> {
    let is_folder =
        |body: &RowBody| matches!(body, RowBody::Folder(folder) if *folder.project == *project);
    let row = list.rows.iter().find(|row| is_folder(&row.body))?;
    Some(row.key.clone())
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
/// then on, whatever the order was before. None where it cannot go: pinned, open and archived
/// projects do not mix, and the place of chats without a project stays last.
///
/// `dragged` and `over` are row keys of folders.
#[must_use]
pub fn folder(
    servers: &[ServerSnapshot],
    options: &ListOptions,
    drag: Drag,
) -> Option<Vec<ProjectKey>> {
    let Folders { order, manual, .. } = options.folders.as_ref()?;
    let world = World::new(servers);
    let directory = Directory::new(servers, &options.hidden_servers, &options.grouping);
    let mut groups = directory.ordered(&world, *order, manual);
    groups.retain(|group| !directory.groups[*group].scratch);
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

    use super::super::sample::{
        HOUR, NOW, at, chat, home, led_by, with_config, with_groups, with_projects,
    };
    use super::super::{ProjectGrouping, ProjectOrder, build};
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
    fn a_folder_can_be_moved_out_of_any_order() {
        let options = ListOptions {
            now: NOW,
            // An explicit scope includes the two empty projects in the sidebar.
            scope: ["top", "a", "b", "c"].map(key).into(),
            folders: Some(Folders::default()),
            ..ListOptions::default()
        };
        let order = |options: &ListOptions| {
            let rows = build(&servers(), options).rows.into_iter();
            let folders = rows.filter_map(|row| match row.body {
                RowBody::Folder(folder) => Some(folder.project),
                _ => None,
            });
            folders.collect::<Vec<ProjectKey>>()
        };
        let before = order(&options);
        assert_eq!(before.len(), 4);
        let row = |at: usize| format!("folder:{}", before[at]);
        let drag = Drag {
            dragged: &row(3),
            over: &row(1),
            lower: false,
        };
        let manual = folder(&servers(), &options, drag).unwrap();
        let moved = ListOptions {
            folders: Some(Folders {
                order: ProjectOrder::Manual,
                manual,
                ..Folders::default()
            }),
            ..options
        };
        let expected = [0, 3, 1, 2].map(|at| before[at].clone());
        assert_eq!(order(&moved), expected);
    }

    #[test]
    fn in_a_project_only_pinned_threads_have_places() {
        let pinned = |project: &str, place: &str| json!({ "projectId": project, "pinnedAt": at(-HOUR), "pinOrderKey": place });
        let threads = home(&[
            ("first", pinned("a", "h")),
            ("second", pinned("a", "p")),
            ("elsewhere", pinned("b", "k")),
            ("lead", json!({ "projectId": "a", "group": led_by("lead") })),
            (
                "below",
                json!({ "projectId": "a", "group": led_by("lead") }),
            ),
            (
                "settled",
                json!({ "projectId": "a", "settledOverride": "settled", "settledAt": at(-HOUR) }),
            ),
        ]);
        let projects = [("a", json!({})), ("b", json!({}))];
        let servers = [with_groups(with_projects(threads, &projects))];
        let options = ListOptions {
            now: NOW,
            folders: Some(Folders::default()),
            ..ListOptions::default()
        };
        let list = build(&servers, &options);
        let folder = |project| format!("folder:{}", key(project));
        let drag = |dragged: &str, over: &str, lower: bool| {
            let dragged = format!("home:{dragged}");
            let drag = Drag {
                dragged: &dragged,
                over,
                lower,
            };
            let target = target(&servers, &options, &list, drag)?;
            Some((target, commands(&servers, &options, &list, drag).commands))
        };

        let (to, commands) = drag("first", "home:lead", true).unwrap();
        assert_eq!(to.verb, Verb::Unpin);
        assert_eq!(to.before.as_deref(), Some(&*folder("a")));
        assert_eq!(commands, [(chat("first"), ThreadCommand::Unpin)]);

        let (_, commands) = drag("second", "home:first", false).unwrap();
        assert!(matches!(
            &commands[..],
            [(moved, ThreadCommand::ReorderPinned { .. })] if *moved == chat("second")
        ));
        let (to, _) = drag("lead", "home:first", true).unwrap();
        assert_eq!(to.verb, Verb::Pin);
        assert_eq!(
            drag("lead", PINNED_LABEL, true),
            None,
            "nothing is above all projects"
        );
        assert_eq!(drag("lead", &folder("b"), true), None, "that is a move");
        assert_eq!(drag("lead", "home:below", true), None, "they go by time");

        let (_, commands) = drag("lead", "shelf:settled", true).unwrap();
        assert_eq!(commands[0], (chat("lead"), ThreadCommand::Settle));
    }

    #[test]
    fn a_workspace_is_put_in_an_order_among_its_equals() {
        let tree = |name: &str, hours: i64| {
            let then = at(-hours * HOUR);
            json!({
                "projectId": "a",
                "worktreePath": format!("/trees/{name}"),
                "createdAt": then,
                "latestUserAuthoredMessageAt": then,
            })
        };
        let mut pinned = tree("pinned", 1);
        pinned["pinnedAt"] = json!(at(-HOUR));
        let threads = home(&[
            ("pinned", pinned),
            ("one", tree("one", 2)),
            ("two", tree("two", 3)),
            ("three", tree("three", 4)),
        ]);
        let servers = [with_projects(threads, &[("a", json!({}))])];
        let mut options = ListOptions {
            now: NOW,
            folders: Some(Folders::default()),
            ..ListOptions::default()
        };
        let names = |options: &ListOptions| {
            let rows = build(&servers, options).rows.into_iter();
            let names = rows.filter_map(|row| match row.body {
                RowBody::Workspace(it) => Some(it.name.clone()),
                _ => None,
            });
            names.collect::<Vec<_>>()
        };
        assert_eq!(names(&options), ["pinned", "one", "two"]);
        let more = build(&servers, &options)
            .rows
            .into_iter()
            .find_map(|row| match row.body {
                RowBody::More(more) if more.worktrees => more.place,
                _ => None,
            })
            .expect("show all worktrees");
        options.folders.as_mut().unwrap().shown_all.insert(more);
        assert_eq!(names(&options), ["pinned", "a", "one", "two", "three"]);
        let drop = |options: &ListOptions, dragged: &str, over: &str| {
            let (dragged, over) = (
                format!("workspace:home:{dragged}"),
                format!("workspace:home:{over}"),
            );
            let drag = Drag {
                dragged: &dragged,
                over: &over,
                lower: false,
            };
            workspace(options, &build(&servers, options), drag)
        };
        for elsewhere in ["/trees/pinned", "/work/a"] {
            assert_eq!(drop(&options, "/trees/three", elsewhere), None);
            assert_eq!(drop(&options, elsewhere, "/trees/three"), None);
        }
        assert_eq!(
            drop(&options, "/trees/one", "/trees/two"),
            None,
            "it is there already"
        );
        let order = drop(&options, "/trees/three", "/trees/one").unwrap();
        options.folders.as_mut().unwrap().workspaces = order;
        assert_eq!(names(&options), ["pinned", "a", "three", "one", "two"]);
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
