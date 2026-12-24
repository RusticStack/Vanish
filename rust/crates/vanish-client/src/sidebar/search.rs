//! The sidebar's search: threads by title, pull request, branch, project and server, then those
//! whose messages match (`searchThreadList` in `threadList.ts`, `paletteSearch.ts`).

mod excerpt;
mod fields;
mod reference;
mod subject;
mod symbols;
mod text;
mod token;

use std::sync::Arc;

use crate::contracts::{
    OrchestrationThreadSearchMatch as Found, OrchestrationThreadSearchSource as Source,
};
use crate::{ChatKey, ServerKey, ServerSnapshot};

pub use excerpt::Part;

use super::list::server_labels;
use super::model::{ListOptions, Millis, ProjectKey};
use super::projects::{Directory, ProjectEntry};
use super::pull_requests;
use super::sections::Sections;
use super::world::{Index, World};
use fields::{Fields, Query, Role};
use subject::{Match, PullRequest, Subject, ThreadQuery, fold_query, path_term};

/// The most threads a search lists for anything but their messages.
const MOST: usize = 50;
/// A message match from here on starts with every word of the query.
const MESSAGE_WORDS: f64 = 0.8;
/// From here on the words stand together in the message.
const MESSAGE_PHRASE: f64 = 1.25;

/// What the servers found in the messages.
#[derive(Debug, Clone, Copy, Default)]
pub struct Messages<'a> {
    /// The query they were asked with. While the user types it lags behind the one on screen.
    pub query: &'a str,
    /// The answers of `orchestration.searchThreads`, one server after the other.
    pub found: &'a [(ServerKey, Found)],
}

/// A thread the search lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub chat: ChatKey,
    pub title: String,
    /// None for a chat without a project.
    pub project: Option<ProjectKey>,
    pub project_title: Option<Arc<str>>,
    /// Named only while there is more than one server.
    pub server_label: Option<Arc<str>>,
    pub settled: bool,
    /// The last activity.
    pub time: Millis,
    /// The number of the pull request the query found.
    pub pull_request: Option<u64>,
    /// Only for a thread listed for its messages.
    pub excerpt: Option<Excerpt>,
}

/// The place of a message where the query was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// The user wrote it, not the agent.
    pub from_user: bool,
    pub parts: Vec<Part>,
    /// What find in the chat starts with.
    pub find: String,
    /// The message; older servers do not name it.
    pub message: Option<String>,
}

/// A thread that can be found.
struct Candidate<'a> {
    index: Index,
    subject: Subject<'a>,
    /// Listed among the settled threads.
    settled: bool,
}

/// The threads a query finds, best first, over the projects and servers the list shows.
/// Archived threads and those given out by another are not among them.
#[must_use]
pub fn search(
    servers: &[ServerSnapshot],
    options: &ListOptions,
    typed: &str,
    messages: Messages,
) -> Vec<Hit> {
    let Some((words, exact)) = fold_query(typed) else {
        return Vec::new();
    };
    let query = ThreadQuery::new(&words, exact);
    let options = everything(options);
    let world = World::new(servers);
    let directory = Directory::new(servers, &options.hidden_servers, &options.grouping);
    let scope = directory.scope(&options.scope, &options.grouping);
    let sections = Sections::new(&world, &directory, scope.as_ref(), &options);
    let candidates = candidates(&world, &directory, &sections, options.now);

    let mut named = rank(&candidates, |candidate, typos| {
        candidate.subject.fit(&query, typos)
    });
    named.truncate(MOST);
    let found = rank_messages(&world, &candidates, messages.found);
    let lead = (messages.query.trim() == typed.trim())
        .then(|| {
            let open = options
                .open
                .as_ref()
                .and_then(|open| world.row_of(open, &options.hidden_servers));
            found.iter().find(|(at, found)| {
                let candidate = &candidates[*at];
                found.quality.unwrap_or(1.0) >= MESSAGE_WORDS
                    && Some(candidate.index) != open
                    && candidate.subject.fit(&query, false).is_none()
            })
        })
        .flatten()
        .map(|(at, _)| *at);

    let is_named = |at: usize| named.iter().any(|(named, _)| *named == at);
    let mut for_messages: Vec<usize> = found
        .iter()
        .map(|(at, _)| *at)
        .filter(|at| !is_named(*at))
        .collect();
    let mut rows: Vec<usize> = named.iter().map(|(at, _)| *at).collect();
    rows.extend(&for_messages);
    if let Some(lead) = lead
        && let Some(to) = named
            .iter()
            .position(|(at, found)| *at != lead && found.context_only)
        && rows.iter().position(|row| *row == lead) > Some(to)
    {
        // Its messages say more than the name of a project.
        rows.retain(|row| *row != lead);
        rows.insert(to, lead);
        if !for_messages.contains(&lead) {
            for_messages.push(lead);
        }
    }

    let labels = server_labels(servers);
    rows.into_iter()
        .map(|at| {
            let candidate = &candidates[at];
            let excerpt = found
                .iter()
                .find(|(found, _)| *found == at && for_messages.contains(&at))
                .map(|(_, found)| Excerpt {
                    from_user: found.source == Source::User,
                    parts: excerpt::parts(&found.snippet, messages.query),
                    find: excerpt::sought(
                        &found.snippet,
                        messages.query,
                        found
                            .quality
                            .is_none_or(|quality| quality >= MESSAGE_PHRASE),
                    ),
                    message: found.message_id.as_ref().map(|id| id.as_str().to_owned()),
                });
            Hit {
                pull_request: found_pull_request(&world, candidate, &query, typed),
                excerpt,
                ..hit(&world, &directory, &labels, candidate)
            }
        })
        .collect()
}

/// The threads with the latest activity, newest first, over the projects and servers the list
/// shows.
#[must_use]
pub fn recent(servers: &[ServerSnapshot], options: &ListOptions, most: usize) -> Vec<Hit> {
    let options = everything(options);
    let world = World::new(servers);
    let directory = Directory::new(servers, &options.hidden_servers, &options.grouping);
    let scope = directory.scope(&options.scope, &options.grouping);
    let sections = Sections::new(&world, &directory, scope.as_ref(), &options);
    let mut candidates = candidates(&world, &directory, &sections, options.now);
    candidates.sort_by_key(|at| std::cmp::Reverse(world.threads[at.index].activity()));
    let labels = server_labels(servers);
    candidates
        .iter()
        .take(most)
        .map(|candidate| hit(&world, &directory, &labels, candidate))
        .collect()
}

/// The same choices with every section open to its end.
fn everything(options: &ListOptions) -> ListOptions {
    ListOptions {
        working_open: true,
        snoozed_open: true,
        settled_open: true,
        settled_shown: usize::MAX,
        drafts: Vec::new(),
        ..options.clone()
    }
}

/// A thread as it is listed, without what a query found in it.
fn hit(
    world: &World,
    directory: &Directory,
    labels: &[Option<Arc<str>>],
    candidate: &Candidate,
) -> Hit {
    let thread = &world.threads[candidate.index];
    let place = directory.place(thread);
    let project = place
        .and_then(|place| directory.group_at(place))
        .map(|group| &directory.groups[group])
        .filter(|project| !project.scratch);
    Hit {
        chat: world.key(candidate.index),
        title: thread.shell.title.clone(),
        project: project.map(|project| project.key.clone()),
        project_title: project
            .and(place)
            .and_then(|place| directory.title_at(place))
            .cloned(),
        server_label: labels[thread.server].clone(),
        settled: candidate.settled,
        time: thread.activity(),
        pull_request: None,
        excerpt: None,
    }
}

fn candidates<'a>(
    world: &World<'a>,
    directory: &Directory<'a>,
    sections: &Sections,
    now: Millis,
) -> Vec<Candidate<'a>> {
    let has_servers = world.servers.len() > 1;
    [
        &sections.pinned,
        &sections.active,
        &sections.working,
        &sections.snoozed,
        &sections.settled,
    ]
    .into_iter()
    .enumerate()
    .flat_map(|(section, threads)| threads.iter().map(move |index| (section == 4, *index)))
    .filter(|(_, index)| {
        let shell = world.threads[*index].shell;
        shell.delegated_from.is_none() && !super::world::has_departed(shell)
    })
    .map(|(settled, index)| {
        let thread = &world.threads[index];
        let server = &world.servers[thread.server];
        let project = directory
            .place(thread)
            .filter(|place| {
                let group = directory.group_at(*place);
                !group.is_some_and(|group| directory.groups[group].scratch)
            })
            .and_then(|(_, place)| server.chats.projects.get_index(place))
            .map(|(_, project)| project.title.as_str());
        let label = has_servers.then_some(server.label.as_str());
        Candidate {
            index,
            subject: Subject::new(thread, project, label, now),
            settled,
        }
    })
    .collect()
}

/// What matches, best first. Typos count only when nothing matches well without them.
fn rank<T>(items: &[T], fit: impl Fn(&T, bool) -> Option<Match>) -> Vec<(usize, Match)> {
    let pass = |typos: bool| -> Vec<(usize, Match)> {
        let items = items.iter().enumerate();
        items
            .filter_map(|(at, item)| Some((at, fit(item, typos)?)))
            .collect()
    };
    let mut ranked = pass(false);
    if !ranked.iter().any(|(_, found)| found.strong) {
        ranked = pass(true);
    }
    ranked.sort_by(|(_, left), (_, right)| left.compare(right));
    ranked
}

/// The message matches of threads that can be found, best first, one for each.
fn rank_messages<'f>(
    world: &World,
    candidates: &[Candidate],
    found: &'f [(ServerKey, Found)],
) -> Vec<(usize, &'f Found)> {
    struct Rank {
        tier: u8,
        quality: f64,
        score: f64,
    }
    let mut place = vec![None; world.threads.len()];
    for (at, candidate) in candidates.iter().enumerate() {
        place[candidate.index] = Some(at);
    }
    let mut ranked: Vec<(Rank, usize, &Found)> = Vec::new();
    for (server, found) in found {
        let chat = ChatKey {
            server: server.clone(),
            thread: found.thread_id.as_str().into(),
        };
        let Some(at) = world.find(&chat).and_then(|index| place[index].take()) else {
            continue;
        };
        let quality = found.quality.unwrap_or(1.0);
        let hits = found.hits.unwrap_or(1) as f64;
        // What the user wrote is easier to remember than what an agent wrote.
        let source = if found.source == Source::User {
            1.35
        } else {
            1.0
        };
        let rank = Rank {
            tier: u8::from(quality >= MESSAGE_WORDS) + u8::from(quality >= MESSAGE_PHRASE),
            quality,
            score: (1.0 + (1.0 + hits).log2()) * candidates[at].subject.boost() * source,
        };
        ranked.push((rank, at, found));
    }
    let sent = |found: &'f Found| found.message_created_at.as_deref().unwrap_or("");
    ranked.sort_by(|(left, _, a), (right, _, b)| {
        (right.tier.cmp(&left.tier))
            .then_with(|| right.quality.total_cmp(&left.quality))
            .then_with(|| right.score.total_cmp(&left.score))
            .then_with(|| sent(b).cmp(sent(a)))
    });
    ranked
        .into_iter()
        .map(|(_, at, found)| (at, found))
        .collect()
}

/// The number a row shows: of the pull request the query names, or of the thread's current one
/// when the query stands in its pull requests.
fn found_pull_request(
    world: &World,
    candidate: &Candidate,
    query: &ThreadQuery,
    typed: &str,
) -> Option<u64> {
    if let Some(named) = candidate.subject.named(query) {
        return Some(named.number);
    }
    let terms = |entry: &PullRequest| {
        let title = entry.title.unwrap_or_default();
        format!("#{} {} {title} ", entry.number, entry.references.join(" "))
    };
    let all: String = candidate.subject.pull_requests.iter().map(terms).collect();
    let all = text::fold_words(&all);
    let words = text::fold_words(typed);
    let is_found = !words.is_empty() && words.split(' ').all(|word| all.contains(word));
    let shell = world.threads[candidate.index].shell;
    is_found
        .then(|| pull_requests::of_thread(shell).shown)
        .flatten()
        .map(|shown| shown.number)
}

/// The projects a query finds, best first, as places in `entries`: by name, then by the names,
/// folders and servers of their checkouts.
#[must_use]
pub fn projects(servers: &[ServerSnapshot], entries: &[ProjectEntry], typed: &str) -> Vec<usize> {
    let label = |key: &ServerKey| {
        let server = servers.iter().find(|server| server.key == *key);
        server.map_or_else(String::new, |server| server.label.clone())
    };
    let terms = |entry: &ProjectEntry| {
        let members = entry.members.iter();
        members
            .flat_map(|member| {
                [
                    member.title.clone(),
                    path_term(&member.path),
                    label(&member.server),
                ]
            })
            .collect()
    };
    let items: Vec<(&str, Vec<String>)> = entries
        .iter()
        .map(|entry| (&*entry.title, terms(entry)))
        .collect();
    names(&items, typed)
}

/// Things a query finds by their name or by words that lead to them, best first, as places in
/// `items`. For commands and settings.
#[must_use]
pub fn names<S: AsRef<str>>(items: &[(&str, Vec<S>)], typed: &str) -> Vec<usize> {
    let Some((words, exact)) = fold_query(typed) else {
        return (0..items.len()).collect();
    };
    let query = Query::new(&words, exact);
    let whole_words = query.is_short();
    // A short word typed in full ("pr") is meant, more than the mere start of a name.
    let weight = if whole_words { 0.8 } else { 0.6 };
    let items: Vec<Fields> = items
        .iter()
        .map(|(name, terms)| {
            let mut fields = Fields::new(name, Role::Content);
            for term in terms {
                fields.add(term.as_ref(), weight, Role::Keyword { whole_words });
            }
            fields
        })
        .collect();
    let ranked = rank(&items, |fields, typos| {
        Some(Match::of_name(fields.fit(&query, typos)?))
    });
    ranked.into_iter().map(|(at, _)| at).collect()
}

/// Whether the servers have to be asked for a query: single letters are not looked up.
#[must_use]
pub fn needs_messages(typed: &str) -> bool {
    subject::unquoted(typed).split(text::is_space).any(|word| {
        let letters = word.chars().count();
        letters >= 3 || (letters == 2 && text::has_cjk(word))
    })
}
