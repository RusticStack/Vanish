//! The sidebar's search: threads by title, pull request, branch, project and server, then those
//! whose messages match.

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

use super::model::{ListOptions, Millis, ProjectKey};
use super::projects::{Directory, ProjectEntry};
use super::pull_requests;
use super::sections::Sections;
use super::world::{Index, World};
use fields::{Fields, Query, Role};
use subject::{
    Match, PullRequest, SubjectScratch, ThreadQuery, boost, fill_pull_requests, fold_query,
    named_in, path_term, usage,
};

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
    pub branch: Option<String>,
    pub server_label: String,
    pub driver: Option<String>,
    pub chat: ChatKey,
    pub title: String,
    /// None for a chat without a project.
    pub project: Option<ProjectKey>,
    pub project_title: Option<Arc<str>>,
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
    pub parts: Vec<Part>,
    /// What find in the chat starts with.
    pub find: String,
    /// The message, when the server names it.
    pub message: Option<String>,
}

/// A thread that can be found.
struct Candidate<'a> {
    index: Index,
    project: Option<&'a str>,
    server: Option<&'a str>,
    usage: f64,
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
    let mut sections = Sections::unsorted(&world, &directory, scope.as_ref(), &options);
    let candidates = candidates(&world, &directory, &sections, options.now);

    let mut scratch = SubjectScratch::new();
    let mut prs: Vec<PullRequest<'_>> = Vec::new();
    let mut run_pass = |typos: bool| -> Vec<(usize, Match)> {
        let mut out = Vec::new();
        for (at, candidate) in candidates.iter().enumerate() {
            let thread = &world.threads[candidate.index];
            fill_pull_requests(thread, &mut prs);
            if let Some(matched) = scratch.fit_thread(
                subject::ThreadSubject {
                    thread,
                    pull_requests: &prs,
                    project: candidate.project,
                    server: candidate.server,
                    usage: candidate.usage,
                    settled: candidate.settled,
                },
                &query,
                typos,
            ) {
                out.push((at, matched));
            }
        }
        out
    };
    let mut named = run_pass(false);
    if !named.iter().any(|(_, found)| found.strong) {
        named = run_pass(true);
    }
    named.sort_by(|(_, left), (_, right)| left.compare(right));
    // Exact ties inherit section sort order; only pay for sorting sections if a tie exists.
    if named
        .windows(2)
        .any(|pair| pair[0].1.compare(&pair[1].1) == std::cmp::Ordering::Equal)
    {
        sections.sort(&world, &options);
        let mut order = vec![usize::MAX; world.threads.len()];
        for (pos, index) in [
            &sections.pinned,
            &sections.active,
            &sections.working,
            &sections.snoozed,
            &sections.settled,
        ]
        .into_iter()
        .flatten()
        .enumerate()
        {
            order[*index] = pos;
        }
        named.sort_by(|(left_at, left), (right_at, right)| {
            left.compare(right).then_with(|| {
                order[candidates[*left_at].index].cmp(&order[candidates[*right_at].index])
            })
        });
    }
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
                let thread = &world.threads[candidate.index];
                fill_pull_requests(thread, &mut prs);
                found.quality.unwrap_or(1.0) >= MESSAGE_WORDS
                    && Some(candidate.index) != open
                    && scratch
                        .fit_thread(
                            subject::ThreadSubject {
                                thread,
                                pull_requests: &prs,
                                project: candidate.project,
                                server: candidate.server,
                                usage: candidate.usage,
                                settled: candidate.settled,
                            },
                            &query,
                            false,
                        )
                        .is_none()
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

    let mut typed_folded: Option<String> = None;
    rows.into_iter()
        .map(|at| {
            let candidate = &candidates[at];
            let thread = &world.threads[candidate.index];
            fill_pull_requests(thread, &mut prs);
            let excerpt = found
                .iter()
                .find(|(found, _)| *found == at && for_messages.contains(&at))
                .map(|(_, found)| Excerpt {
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
                pull_request: found_pull_request(
                    &world,
                    candidate,
                    &prs,
                    &query,
                    typed,
                    &mut typed_folded,
                ),
                excerpt,
                ..hit(&world, &directory, candidate)
            }
        })
        .collect()
}

/// Return to the last chat visited in this project, falling back to recent activity.
#[must_use]
pub fn last_in_project(
    servers: &[ServerSnapshot],
    options: &ListOptions,
    key: &str,
) -> Option<ChatKey> {
    let world = World::new(servers);
    let directory = Directory::new(servers, &options.hidden_servers, &options.grouping);
    let project = directory.groups.iter().position(|g| &*g.key == key)?;
    let (index, _) = world
        .listed(|thread| directory.group_of(thread) == Some(project))
        .max_by_key(|(_, thread)| (thread.visited(), thread.activity()))?;
    Some(world.key(index))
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
    candidates
        .iter()
        .take(most)
        .map(|candidate| hit(&world, &directory, candidate))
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
fn hit(world: &World, directory: &Directory, candidate: &Candidate) -> Hit {
    let thread = &world.threads[candidate.index];
    let place = directory.place(thread);
    let project = place
        .and_then(|place| directory.group_at(place))
        .map(|group| &directory.groups[group])
        .filter(|project| !project.scratch);
    Hit {
        chat: world.key(candidate.index),
        branch: thread.shell.branch.clone(),
        server_label: world.servers[thread.server].label.clone(),
        driver: world.servers[thread.server]
            .config
            .as_ref()
            .and_then(|config| {
                let id = super::list::account(thread);
                config
                    .providers
                    .iter()
                    .find(|p| p.instance_id.as_str() == id)
                    .map(|p| p.driver.as_str().to_owned())
            }),
        title: thread.shell.title.clone(),
        project: project.map(|project| project.key.clone()),
        project_title: project
            .and(place)
            .and_then(|place| directory.title_at(place))
            .cloned(),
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
            project,
            server: label,
            usage: usage(thread, now),
            settled,
        }
    })
    .collect()
}

/// What matches, best first. Typos count only when nothing matches well without them.
fn rank<T>(items: &[T], mut fit: impl FnMut(&T, bool) -> Option<Match>) -> Vec<(usize, Match)> {
    let mut pass = |typos: bool| -> Vec<(usize, Match)> {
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
    if found.is_empty() {
        return Vec::new();
    }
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
            score: (1.0 + (1.0 + hits).log2()) * boost(candidates[at].usage) * source,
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
    pull_requests: &[PullRequest<'_>],
    query: &ThreadQuery,
    typed: &str,
    typed_folded: &mut Option<String>,
) -> Option<u64> {
    if let Some(named) = named_in(pull_requests, query) {
        return Some(named.number);
    }
    if pull_requests.is_empty() {
        return None;
    }
    let mut all = String::new();
    for entry in pull_requests {
        let title = entry.title.unwrap_or_default();
        use std::fmt::Write as _;
        let _ = write!(
            all,
            "#{} {}#{} ",
            entry.number, entry.repository, entry.number
        );
        all.push_str(entry.url);
        if let Some(extra) = entry.extra_url {
            all.push(' ');
            all.push_str(extra);
        }
        all.push(' ');
        all.push_str(title);
        all.push(' ');
    }
    let all = text::fold_words(&all);
    let words = typed_folded.get_or_insert_with(|| text::fold_words(typed));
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
    let mut fields = Fields::empty();
    let ranked = rank(items, |&(name, ref terms), typos| {
        fields.reset(name, Role::Content);
        for term in terms {
            fields.add(name, term.as_ref(), weight, Role::Keyword { whole_words });
        }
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
