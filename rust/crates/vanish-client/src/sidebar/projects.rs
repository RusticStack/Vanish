//! Projects as the sidebar groups them: one repository can be a project on several servers.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use crate::contracts::{DateTimeUtc, ProjectIconOverride, RepositoryIdentity};
use crate::{Id, ProjectShell, ServerKey, ServerSnapshot};

use super::collate;
use super::model::{GroupingMode, Millis, ProjectGrouping, ProjectKey, ProjectOrder};
use super::thread::{Thread, millis};
use super::world::World;

/// The key of the group for chats without a project. No repository can have it.
pub const NO_PROJECT: &str = "\0no-project";
pub(crate) const NO_PROJECT_TITLE: &str = "No project";

/// One project of the filter menu, the new-chat choice and the palette.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectEntry {
    pub key: ProjectKey,
    pub title: Arc<str>,
    /// Shortest distinguishing path in the directory for projects with the same title.
    pub hint: Option<String>,
    /// Includes history. Only present when listing the directory.
    pub chat_count: Option<u32>,
    /// Its checkouts. The first is where a new chat starts unless another is asked for.
    pub members: Vec<ProjectMember>,
    pub pinned: bool,
    pub archived: bool,
    /// The place of chats without a project.
    pub scratch: bool,
    /// The icon someone chose, from the first member that has one.
    pub icon: Option<ProjectIconOverride>,
    /// The icon file found in a checkout, and the checkout it lies in.
    pub favicon: Option<Favicon>,
    /// The user's last message in one of its chats, or when it last changed.
    pub last_activity: Option<Millis>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMember {
    pub server: ServerKey,
    pub project: Id,
    pub title: String,
    pub path: String,
    /// What `ProjectGrouping::overrides` calls this checkout.
    pub override_key: Arc<str>,
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Favicon {
    pub server: ServerKey,
    pub project: Id,
    pub path: String,
}

/// A project by its server's and its own place in the snapshots.
pub(crate) type Place = (usize, usize);

#[derive(Debug)]
pub(crate) struct Group<'a> {
    pub key: ProjectKey,
    pub title: Arc<str>,
    /// Stands for the group: this machine's checkout, else the repository's root, else the first.
    pub lead: &'a ProjectShell,
    /// One project per folder, the lead first among them where it stands.
    pub members: Vec<(Place, &'a ProjectShell, Arc<str>)>,
    pub pinned: bool,
    pub archived: bool,
    pub scratch: bool,
}

/// The groups, and which one each project belongs to.
pub(crate) struct Directory<'a> {
    pub groups: Vec<Group<'a>>,
    /// Per server and project: its group, and its own title where the group's would hide that it
    /// is a folder inside the repository.
    entries: Vec<Vec<(usize, Option<Arc<str>>)>>,
    servers: &'a [ServerSnapshot],
}

/// Projects that share a folder on one server.
struct Folder<'a> {
    path: String,
    server: usize,
    projects: Vec<(Place, &'a ProjectShell)>,
}

impl<'a> Directory<'a> {
    pub fn new(
        servers: &'a [ServerSnapshot],
        hidden: &BTreeSet<ServerKey>,
        grouping: &ProjectGrouping,
    ) -> Self {
        let mut folders: Vec<Folder> = Vec::new();
        let mut folder_of: Vec<Vec<usize>> = Vec::with_capacity(servers.len());
        for (at, server) in servers.iter().enumerate() {
            let mut own = Vec::new();
            if !hidden.contains(&server.key) {
                let first = folders.len();
                let mut known: HashMap<String, usize> = HashMap::new();
                for (place, project) in server.chats.projects.values().enumerate() {
                    let path = normalize_path(&project.workspace_root);
                    let folder = *known.entry(path).or_insert_with_key(|path| {
                        folders.push(Folder {
                            path: path.clone(),
                            server: at,
                            projects: Vec::new(),
                        });
                        folders.len() - 1
                    });
                    debug_assert!(folder >= first);
                    folders[folder].projects.push(((at, place), project));
                    own.push(folder);
                }
            }
            folder_of.push(own);
        }
        let scratch_roots: Vec<Option<String>> = servers
            .iter()
            .map(|server| {
                let root = server.config.as_ref()?.scratch_workspace_root.as_deref()?;
                Some(normalize_path(root)).filter(|root| !root.is_empty())
            })
            .collect();

        let mut drafts: Vec<Draft> = Vec::new();
        let mut group_of: HashMap<ProjectKey, usize> = HashMap::new();
        let mut group_of_folder = Vec::with_capacity(folders.len());
        let mut key_buf = String::new();
        for folder in &folders {
            let member = Checkout::new(folder, servers, &scratch_roots, grouping, &mut key_buf);
            let group = match group_of.get(&member.group) {
                Some(&group) => group,
                None => {
                    let group = drafts.len();
                    drafts.push(Draft::default());
                    group_of.insert(member.group.clone(), group);
                    group
                }
            };
            drafts[group].checkouts.push(member);
            group_of_folder.push(group);
        }
        let mut entries = Vec::with_capacity(servers.len());
        for (server, folders) in folder_of.iter().enumerate() {
            let mut own = Vec::with_capacity(folders.len());
            for (place, folder) in folders.iter().enumerate() {
                let group = group_of_folder[*folder];
                let project = servers[server].chats.projects.get_index(place);
                let own_title = project.and_then(|(_, project)| {
                    let key = &drafts[group].checkouts[0].group;
                    is_folder_of_repository(key, identity(project), &project.workspace_root)
                        .then(|| project.title.as_str().into())
                });
                own.push((group, own_title));
            }
            entries.push(own);
        }
        let this_machine = servers.iter().position(|server| server.this_machine);
        Self {
            groups: drafts
                .into_iter()
                .map(|draft| draft.finish(this_machine))
                .collect(),
            entries,
            servers,
        }
    }

    /// The place of a thread's project; None while the project is unknown or its server hidden.
    pub fn place(&self, thread: &Thread) -> Option<Place> {
        let entries = &self.entries[thread.server];
        if entries.is_empty() {
            return None;
        }
        let projects = &self.servers[thread.server].chats.projects;
        let find = || projects.get_index_of(thread.shell.project_id.as_str());
        Some((thread.server, (*thread.project.get_or_init(find))?))
    }

    pub fn group_at(&self, place: Place) -> Option<usize> {
        Some(self.entries.get(place.0)?.get(place.1)?.0)
    }

    pub fn group_of(&self, thread: &Thread) -> Option<usize> {
        self.group_at(self.place(thread)?)
    }

    /// The name a row gives its thread's project.
    pub fn title_at(&self, place: Place) -> Option<&Arc<str>> {
        let (group, own_title) = self.entries.get(place.0)?.get(place.1)?;
        Some(own_title.as_ref().unwrap_or(&self.groups[*group].title))
    }

    /// The groups a filter names, or None when it names none that can be shown.
    pub fn scope(
        &self,
        keys: &BTreeSet<ProjectKey>,
        grouping: &ProjectGrouping,
    ) -> Option<HashSet<usize>> {
        if keys.is_empty() {
            return None;
        }
        let mut scope: HashSet<usize> = HashSet::new();
        for key in keys {
            let group = self
                .groups
                .iter()
                .position(|group| group.key == *key)
                .or_else(|| {
                    // Saved before its project became the place for chats without one.
                    self.groups.iter().position(|group| {
                        group.scratch
                            && group.members.iter().any(|(_, project, path)| {
                                **path == **key
                                    || repository_key(
                                        identity(project),
                                        &project.workspace_root,
                                        mode(grouping, path),
                                    )
                                    .is_some_and(|own| *own == **key)
                            })
                    })
                });
            scope.extend(group.filter(|group| !self.groups[*group].archived));
        }
        (!scope.is_empty()).then_some(scope)
    }

    /// Every group in the order of a list: by activity, by age, or as someone arranged them.
    pub fn ordered(&self, world: &World, order: ProjectOrder, manual: &[ProjectKey]) -> Vec<usize> {
        if order == ProjectOrder::Manual {
            let mut groups: Vec<usize> = (0..self.groups.len()).collect();
            let rank: HashMap<&str, usize> = manual
                .iter()
                .enumerate()
                .rev()
                .map(|(at, key)| (&**key, at))
                .collect();
            groups.sort_by_key(|group| {
                let rank = rank.get(&*self.groups[*group].key);
                rank.copied().unwrap_or(usize::MAX)
            });
            return groups;
        }
        self.by_time(&self.times(world, order, |_| {}))
    }

    fn by_time(&self, times: &[Option<Millis>]) -> Vec<usize> {
        let mut groups: Vec<usize> = (0..self.groups.len()).collect();
        groups.sort_by(|left, right| {
            let (a, b) = (&self.groups[*left], &self.groups[*right]);
            Reverse(times[*left])
                .cmp(&Reverse(times[*right]))
                .then_with(|| collate::compare(&a.lead.title, &b.lead.title))
                .then_with(|| collate::compare(&a.key, &b.key))
        });
        groups
    }

    /// The time each group is ordered by: its newest thread's, else its own.
    fn times(
        &self,
        world: &World,
        order: ProjectOrder,
        mut count: impl FnMut(usize),
    ) -> Vec<Option<Millis>> {
        let mut times: Vec<Option<Millis>> = vec![None; self.groups.len()];
        for (_, thread) in world.listed(|_| true) {
            if let Some(group) = self.group_of(thread) {
                count(group);
                let time = match order {
                    ProjectOrder::Created => thread.created(),
                    _ => user_time(thread),
                };
                times[group] = times[group].max(Some(time));
            }
        }
        for (time, group) in times.iter_mut().zip(&self.groups) {
            if time.is_none() {
                *time = parse(match order {
                    ProjectOrder::Created => &group.lead.created_at,
                    _ => &group.lead.updated_at,
                });
            }
        }
        times
    }

    /// Puts pinned groups first and drops archived ones.
    pub fn pickable(&self, order: &[usize]) -> Vec<usize> {
        let open = |pinned: bool| {
            order.iter().copied().filter(move |group| {
                let group = &self.groups[*group];
                !group.archived && group.pinned == pinned
            })
        };
        open(true).chain(open(false)).collect()
    }
}

/// When the user last wrote in it. Agents also post as the user: those messages do not count.
fn user_time(thread: &Thread) -> Millis {
    match thread.shell.latest_user_authored_message_at {
        Some(at) => millis(at).unwrap_or_else(|| thread.created()),
        None => millis(thread.shell.latest_user_message_at)
            .unwrap_or_else(|| thread.shell.updated_at.epoch_millis()),
    }
}

/// A folder's project, with what groups it.
struct Checkout<'a> {
    place: Place,
    project: &'a ProjectShell,
    /// Of this project, or of an older one in the same folder that knows its repository.
    identity: Option<&'a RepositoryIdentity>,
    override_key: Arc<str>,
    group: ProjectKey,
    scratch: bool,
}

impl<'a> Checkout<'a> {
    fn new(
        folder: &Folder<'a>,
        servers: &[ServerSnapshot],
        scratch_roots: &[Option<String>],
        grouping: &ProjectGrouping,
        key_buf: &mut String,
    ) -> Self {
        let newest = |projects: &[(Place, &'a ProjectShell)]| match projects {
            [only] => Some(*only),
            projects => projects
                .iter()
                .copied()
                .max_by_key(|(_, project)| (freshness(project), project.id.as_str().to_owned())),
        };
        let (place, project) = newest(&folder.projects).unwrap_or(folder.projects[0]);
        let source = if project.repository_identity == Some(None) {
            let identified: Vec<_> = folder
                .projects
                .iter()
                .copied()
                .filter(|(_, project)| project.repository_identity != Some(None))
                .collect();
            newest(&identified).map_or(project, |(_, project)| project)
        } else {
            project
        };
        key_buf.clear();
        let _ = write!(key_buf, "{}:{}", servers[folder.server].key, folder.path);
        let override_key: Arc<str> = Arc::from(key_buf.as_str());
        let scratch = scratch_roots[folder.server].as_ref() == Some(&folder.path);
        let identity = identity(source);
        let group = if scratch {
            NO_PROJECT.into()
        } else {
            repository_key(
                identity,
                &source.workspace_root,
                mode(grouping, &override_key),
            )
            .map_or_else(|| override_key.clone(), |key| key.as_ref().into())
        };
        Self {
            place,
            project,
            identity,
            override_key,
            group,
            scratch,
        }
    }

    fn is_root(&self) -> bool {
        relative_path(identity(self.project), &self.project.workspace_root)
            .is_some_and(|path| path.is_empty())
    }
}

#[derive(Default)]
struct Draft<'a> {
    checkouts: Vec<Checkout<'a>>,
}

impl<'a> Draft<'a> {
    fn finish(self, this_machine: Option<usize>) -> Group<'a> {
        let checkouts = match <[Checkout<'a>; 1]>::try_from(self.checkouts) {
            Ok([only]) => {
                let title: Arc<str> = if only.scratch {
                    NO_PROJECT_TITLE.into()
                } else {
                    only.project.title.as_str().into()
                };
                return Group {
                    key: only.group,
                    title,
                    lead: only.project,
                    pinned: is_set(&only.project.pinned_at),
                    archived: is_set(&only.project.archived_at),
                    scratch: only.scratch,
                    members: vec![(only.place, only.project, only.override_key)],
                };
            }
            Err(checkouts) => checkouts,
        };
        let archived = checkouts
            .iter()
            .all(|checkout| is_set(&checkout.project.archived_at));
        let candidates = || {
            checkouts
                .iter()
                .filter(|checkout| archived || !is_set(&checkout.project.archived_at))
        };
        // Its repository's root, else the first.
        let lead_of = |candidates: &[&Checkout<'a>]| {
            (candidates
                .iter()
                .find(|checkout| candidates.len() > 1 && checkout.is_root()))
            .or(candidates.first())
            .map(|checkout| checkout.project)
        };
        let here: Vec<_> = candidates()
            .filter(|checkout| Some(checkout.place.0) == this_machine)
            .collect();
        let lead = lead_of(&here)
            .or_else(|| lead_of(&candidates().collect::<Vec<_>>()))
            .unwrap_or(checkouts[0].project);
        let key = checkouts[0].group.clone();
        let scratch = checkouts.iter().any(|checkout| checkout.scratch);
        let title = if scratch {
            NO_PROJECT_TITLE.into()
        } else if checkouts.len() > 1 {
            shared_title(&key, lead, &checkouts).into()
        } else {
            lead.title.as_str().into()
        };
        Group {
            key,
            title,
            lead,
            pinned: checkouts
                .iter()
                .any(|checkout| is_set(&checkout.project.pinned_at)),
            archived,
            scratch,
            members: checkouts
                .into_iter()
                .map(|checkout| (checkout.place, checkout.project, checkout.override_key))
                .collect(),
        }
    }
}

fn is_set(at: &Option<Option<String>>) -> bool {
    matches!(at, Some(Some(_)))
}

fn parse(at: &str) -> Option<Millis> {
    DateTimeUtc::parse(at).map(DateTimeUtc::epoch_millis)
}

fn freshness(project: &ProjectShell) -> Millis {
    parse(&project.updated_at)
        .or_else(|| parse(&project.created_at))
        .unwrap_or(0)
}

fn mode(grouping: &ProjectGrouping, checkout: &str) -> GroupingMode {
    grouping
        .overrides
        .get(checkout)
        .copied()
        .unwrap_or(grouping.mode)
}

fn identity(project: &ProjectShell) -> Option<&RepositoryIdentity> {
    project.repository_identity.as_ref()?.as_ref()
}

/// The name several checkouts of one repository go by.
fn shared_title(key: &str, lead: &ProjectShell, checkouts: &[Checkout]) -> String {
    fn only<'t>(values: impl Iterator<Item = Option<&'t str>>) -> Vec<&'t str> {
        let mut unique = Vec::new();
        for value in values.flatten().map(str::trim) {
            if !value.is_empty() && !unique.contains(&value) {
                unique.push(value);
            }
        }
        unique
    }
    let is_renamed = |checkout: &&Checkout| checkout.project.has_custom_title == Some(true);
    // A rename reaches the checkouts of its moment; one added later still has its folder's name.
    // A renamed folder inside the repository does not name the repository.
    let renamed = only(
        checkouts
            .iter()
            .filter(is_renamed)
            .filter(|checkout| {
                let root = &checkout.project.workspace_root;
                !is_folder_of_repository(key, checkout.identity, root)
            })
            .map(|checkout| Some(checkout.project.title.as_str())),
    );
    if let [title] = renamed[..] {
        return title.to_owned();
    }
    let names_folder = checkouts.iter().any(|checkout| {
        checkout.identity.is_some_and(|identity| {
            key.strip_prefix(repository_of(identity))
                .is_some_and(|rest| rest.starts_with("::"))
        })
    });
    if names_folder {
        return lead.title.clone();
    }
    let titles = only(
        checkouts
            .iter()
            .map(|checkout| Some(checkout.project.title.as_str())),
    );
    let displayed = only(
        checkouts
            .iter()
            .map(|checkout| display_name(checkout.identity?)),
    );
    let names = only(
        checkouts
            .iter()
            .map(|checkout| checkout.identity?.name.as_deref()),
    );
    if let [title] = titles[..]
        && (checkouts.iter().any(|checkout| is_renamed(&checkout))
            || (!displayed.contains(&title) && !names.contains(&title)))
    {
        return title.to_owned();
    }
    if let [name] = displayed[..] {
        return name.to_owned();
    }
    if let [name] = names[..] {
        return name.to_owned();
    }
    // Clones can disagree on the casing of the repository's name; the lead's counts.
    identity(lead)
        .filter(|identity| repository_of(identity) == key)
        .and_then(|identity| display_name(identity).or(identity.name.as_deref()))
        .unwrap_or(&lead.title)
        .to_owned()
}

/// The repository a checkout belongs to; for a fork the one it came from.
fn repository_of(identity: &RepositoryIdentity) -> &str {
    identity
        .origin
        .as_ref()
        .map_or(&identity.canonical_key, |origin| &origin.canonical_key)
}

fn display_name(identity: &RepositoryIdentity) -> Option<&str> {
    match &identity.origin {
        Some(origin) => Some(
            origin
                .display_name
                .as_deref()
                .unwrap_or(&origin.canonical_key),
        ),
        None => identity.display_name.as_deref(),
    }
}

/// The key that groups a checkout with others of its repository. None keeps it separate.
fn repository_key<'a>(
    identity: Option<&'a RepositoryIdentity>,
    root: &str,
    mode: GroupingMode,
) -> Option<Cow<'a, str>> {
    if mode == GroupingMode::Separate {
        return None;
    }
    let key = identity
        .map(repository_of)
        .filter(|key| !key.is_empty() && !key.contains('\0'))?;
    match mode {
        GroupingMode::RepositoryPath => Some(
            relative_path(identity, root)
                .filter(|path| !path.is_empty())
                .map_or(Cow::Borrowed(key), |path| {
                    Cow::Owned(format!("{key}::{path}"))
                }),
        ),
        _ => Some(Cow::Borrowed(key)),
    }
}

/// Whether a project is only a folder inside the repository its group stands for.
fn is_folder_of_repository(group: &str, identity: Option<&RepositoryIdentity>, root: &str) -> bool {
    identity.is_some_and(|known| repository_of(known) == group)
        && relative_path(identity, root).is_some_and(|path| !path.is_empty())
}

fn is_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    matches!(bytes, [letter, b':'] | [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic())
}

fn is_windows_path(path: &str) -> bool {
    path.starts_with(r"\\") || is_drive_path(path)
}

/// A folder's path as it is compared: Windows paths without case and with `\` alone.
pub(crate) fn normalize_path(path: &str) -> String {
    let path = path.trim();
    let is_root = matches!(path, "" | "/" | r"\") || (is_drive_path(path) && path.len() <= 3);
    let mut trimmed = Cow::Borrowed(path);
    if !is_root {
        let short = if path.starts_with('/') {
            path.trim_end_matches('/')
        } else {
            path.trim_end_matches(['/', '\\'])
        };
        if is_drive_path(short) && short.len() == 2 {
            trimmed = Cow::Owned(format!(r"{short}\"));
        } else if !short.is_empty() {
            trimmed = Cow::Borrowed(short);
        }
    }
    if is_windows_path(&trimmed) {
        let mut out = String::with_capacity(trimmed.len());
        for c in trimmed.chars() {
            if c == '/' {
                out.push('\\');
            } else if c.is_ascii() {
                out.push(c.to_ascii_lowercase());
            } else {
                out.extend(c.to_lowercase());
            }
        }
        out
    } else {
        trimmed.into_owned()
    }
}

/// Where a project lies inside its repository, with `/`; empty for its root.
fn relative_path(identity: Option<&RepositoryIdentity>, root: &str) -> Option<String> {
    let repository = identity?.root_path.as_deref()?.trim();
    if repository.is_empty() {
        return None;
    }
    let project = normalize_path(root);
    // Git for Windows writes `//server/share`.
    let share = repository.strip_prefix("//").filter(|rest| {
        let mut parts = rest.split(['/', '\\']);
        let is_share = parts.next().is_some_and(|server| {
            !server.is_empty() && rest.as_bytes().get(server.len()) == Some(&b'/')
        }) && parts.next().is_some_and(|share| !share.is_empty());
        is_share && project.starts_with(r"\\")
    });
    let repository = match share {
        Some(rest) => normalize_path(&format!(r"\\{rest}")),
        None => normalize_path(repository),
    };
    if project.is_empty() || repository.is_empty() {
        return None;
    }
    if project == repository {
        return Some(String::new());
    }
    let is_windows =
        is_windows_path(&repository) || (!repository.starts_with('/') && repository.contains('\\'));
    let separator = if is_windows { '\\' } else { '/' };
    let inside = project.strip_prefix(&repository)?;
    let inside = if repository.ends_with(separator) {
        inside
    } else {
        inside.strip_prefix(separator)?
    };
    Some(if is_windows {
        inside.replace('\\', "/")
    } else {
        inside.to_owned()
    })
}

/// The projects of all servers: open ones first and pinned before the rest, then archived ones.
#[must_use]
pub fn projects(
    servers: &[ServerSnapshot],
    grouping: &ProjectGrouping,
    order: ProjectOrder,
    manual: &[ProjectKey],
) -> Vec<ProjectEntry> {
    let world = World::new(servers);
    let directory = Directory::new(servers, &BTreeSet::new(), grouping);
    let mut counts = vec![0; directory.groups.len()];
    let times = directory.times(&world, ProjectOrder::Updated, |at| counts[at] += 1);
    let ordered = if order == ProjectOrder::Updated {
        directory.by_time(&times)
    } else {
        directory.ordered(&world, order, manual)
    };
    let archived = ordered
        .iter()
        .copied()
        .filter(|group| directory.groups[*group].archived);
    let mut entries: Vec<_> = directory
        .pickable(&ordered)
        .into_iter()
        .chain(archived)
        .map(|at| {
            let mut entry = entry(servers, &directory.groups[at]);
            entry.last_activity = times[at];
            entry.chat_count = Some(counts[at]);
            entry
        })
        .collect();
    let mut named = HashMap::<String, Vec<usize>>::new();
    for (at, entry) in entries.iter().enumerate() {
        if !entry.archived && !entry.scratch {
            named
                .entry(entry.title.to_lowercase())
                .or_default()
                .push(at);
        }
    }
    for same in named.values().filter(|same| same.len() > 1) {
        for &at in same {
            entries[at].hint = project_hint(servers, &entries, same, at);
        }
    }
    entries
}

fn project_hint(
    servers: &[ServerSnapshot],
    entries: &[ProjectEntry],
    same: &[usize],
    at: usize,
) -> Option<String> {
    let first = |at: usize| entries[at].members.iter().find(|m| !m.archived);
    let member = first(at)?;
    let path = member.path.trim_end_matches(['/', '\\']);
    let parts: Vec<_> = path.rsplit(['/', '\\']).collect();
    let shared = same
        .iter()
        .filter(|&&other| other != at)
        .filter_map(|&other| first(other))
        .map(|other| {
            other
                .path
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .zip(&parts)
                .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
                .count()
        })
        .max()
        .unwrap_or_default();
    if shared == parts.len() {
        let server = servers.iter().find(|server| server.key == member.server)?;
        return Some(format!("{} · {path}", server.label));
    }
    Some(
        parts[..=shared]
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// The entry one project belongs to, with all its checkouts, also when it is archived.
#[must_use]
pub fn entry_of(
    servers: &[ServerSnapshot],
    grouping: &ProjectGrouping,
    server: &ServerKey,
    project: &str,
) -> Option<ProjectEntry> {
    let at = servers.iter().position(|known| known.key == *server)?;
    let place = (at, servers[at].chats.projects.get_index_of(project)?);
    let directory = Directory::new(servers, &BTreeSet::new(), grouping);
    let group = directory.group_at(place)?;
    Some(entry(servers, &directory.groups[group]))
}

fn entry(servers: &[ServerSnapshot], group: &Group) -> ProjectEntry {
    // The lead first: its icon and folder come before those of the others.
    let is_lead = |project: &ProjectShell| std::ptr::eq(project, group.lead);
    let mut members: Vec<_> = group.members.iter().collect();
    members.sort_by_key(|(_, project, _)| !is_lead(project));
    let key = |(server, _): Place| servers[server].key.clone();
    let id = |project: &ProjectShell| Id::from(project.id.as_str());
    ProjectEntry {
        key: group.key.clone(),
        hint: None,
        chat_count: None,
        title: group.title.clone(),
        members: members
            .iter()
            .map(|(place, project, override_key)| ProjectMember {
                server: key(*place),
                project: id(project),
                title: project.title.clone(),
                path: project.workspace_root.clone(),
                override_key: override_key.clone(),
                archived: is_set(&project.archived_at),
            })
            .collect(),
        pinned: group.pinned,
        archived: group.archived,
        scratch: group.scratch,
        icon: members
            .iter()
            .find_map(|(_, project, _)| project.project_icon.as_ref()?.as_ref()?.0.clone()),
        favicon: members.iter().find_map(|(place, project, _)| {
            Some(Favicon {
                server: key(*place),
                project: id(project),
                path: project.favicon_path.clone()??,
            })
        }),
        last_activity: None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::sample::{home, with_projects};
    use super::*;

    #[test]
    fn activity_follows_the_latest_user_message_in_every_project_order() {
        use super::super::sample::{HOUR, NOW, at};

        let threads = home(&[
            (
                "newer",
                json!({"projectId":"new", "createdAt":at(-2 * HOUR), "latestUserAuthoredMessageAt":at(-2 * HOUR)}),
            ),
            (
                "older",
                json!({"projectId":"old", "createdAt":at(-4 * HOUR), "latestUserAuthoredMessageAt":at(-HOUR)}),
            ),
            (
                "oldest",
                json!({"projectId":"old", "createdAt":at(-5 * HOUR), "latestUserAuthoredMessageAt":at(-5 * HOUR)}),
            ),
        ]);
        let servers = [with_projects(
            threads,
            &[("new", json!({})), ("old", json!({}))],
        )];
        let grouping = ProjectGrouping::default();
        let activity = |entries: &[ProjectEntry]| {
            entries
                .iter()
                .map(|one| (one.title.to_string(), one.last_activity))
                .collect::<Vec<_>>()
        };
        let updated = projects(&servers, &grouping, ProjectOrder::Updated, &[]);
        let first = ("old".to_owned(), Some(NOW - HOUR));
        let second = ("new".to_owned(), Some(NOW - 2 * HOUR));
        assert_eq!(activity(&updated), [first.clone(), second.clone()]);
        let manual = [updated[1].key.clone(), updated[0].key.clone()];
        for order in [ProjectOrder::Created, ProjectOrder::Manual] {
            let entries = projects(&servers, &grouping, order, &manual);
            assert_eq!(activity(&entries), [second.clone(), first.clone()]);
        }
    }

    #[test]
    fn a_checkout_with_a_rule_of_its_own_leaves_its_repository() {
        let known = json!({ "repositoryIdentity": {
            "canonicalKey": "github.com/acme/harbor",
            "locator": { "source": "git-remote", "remoteName": "origin", "remoteUrl": "https://github.com/acme/harbor" },
        } });
        let here = with_projects(home(&[]), &[("harbor", known.clone())]);
        let mut there = with_projects(home(&[]), &[("copy", known)]);
        there.key = ServerKey::new("studio");
        there.this_machine = false;
        let servers = [here, there];
        let members = |grouping: &ProjectGrouping| -> Vec<Arc<str>> {
            let entry = entry_of(&servers, grouping, &ServerKey::new("studio"), "copy").unwrap();
            entry
                .members
                .into_iter()
                .map(|one| one.override_key)
                .collect()
        };
        let mut grouping = ProjectGrouping::default();
        let together = members(&grouping);
        assert_eq!(together.len(), 2);

        let rule = (together[1].clone(), GroupingMode::Separate);
        grouping.overrides = [rule].into();
        assert_eq!(members(&grouping), together[1..]);
    }

    #[test]
    fn paths_compare_as_their_system_does() {
        for (path, normal) in [
            (r"C:\Work\App\", r"c:\work\app"),
            ("C:/Work/App", r"c:\work\app"),
            (r"C:\", r"c:\"),
            ("C:", "c:"),
            ("/srv/App//", "/srv/App"),
            ("/", "/"),
            (r"\\nas\Share\x\", r"\\nas\share\x"),
            (" ~/app/ ", "~/app"),
        ] {
            assert_eq!(normalize_path(path), normal, "{path}");
        }
    }
}
