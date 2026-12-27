//! Archived threads: what a server keeps of them, and the list the page shows.
//!
//! They are not part of a client's live state. The page asks for them and lets go of them.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2ArchivedShellSnapshot, OrchestrationV2ThreadShell, ProjectIconOverride,
};

/// What one server has archived, no more of each thread than the page needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Archived {
    projects: Vec<Project>,
    /// Newest first within a project.
    threads: HashMap<String, Vec<Thread>>,
}

#[derive(Debug, Clone, PartialEq)]
struct Project {
    id: String,
    title: String,
    folder: String,
    icon: Option<ProjectIconOverride>,
    /// The picture somebody chose in the folder.
    favicon: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Thread {
    id: String,
    title: String,
    /// The title to search in.
    folded: String,
    /// Epoch milliseconds.
    archived_at: i64,
    created_at: i64,
}

impl Archived {
    /// Keeps what the page needs of the server's answer.
    #[must_use]
    pub fn read(snapshot: OrchestrationV2ArchivedShellSnapshot) -> Self {
        let along = with_their_parent(&snapshot.threads);
        let mut threads: HashMap<String, Vec<Thread>> = HashMap::new();
        for thread in snapshot.threads {
            if along.contains(thread.id.as_str()) {
                continue;
            }
            let created_at = thread.created_at.epoch_millis();
            let of_project = threads
                .entry(thread.project_id.as_str().to_owned())
                .or_default();
            of_project.push(Thread {
                id: thread.id.as_str().to_owned(),
                folded: thread.title.to_lowercase(),
                title: thread.title,
                archived_at: thread
                    .archived_at
                    .map_or(created_at, |at| at.epoch_millis()),
                created_at,
            });
        }
        for of_project in threads.values_mut() {
            of_project.sort_by_key(|thread| std::cmp::Reverse(thread.archived_at));
        }
        let projects = snapshot.projects.into_iter().map(|project| Project {
            id: project.id.as_str().to_owned(),
            title: project.title,
            folder: project.workspace_root,
            icon: project.project_icon.flatten().and_then(|icon| icon.0),
            favicon: project.favicon_path.flatten(),
        });
        Self {
            projects: projects.collect(),
            threads,
        }
    }

    /// Whether the thread is archived here.
    #[must_use]
    pub fn has(&self, thread: &str) -> bool {
        self.threads
            .values()
            .flatten()
            .any(|kept| kept.id == thread)
    }

    /// Takes out a thread that was brought back or deleted.
    pub fn forget(&mut self, thread: &str) {
        for of_project in self.threads.values_mut() {
            of_project.retain(|kept| kept.id != thread);
        }
    }
}

/// The subagents and side chats that went into the archive with their chat. They come back with it,
/// so they need no line of their own.
fn with_their_parent(threads: &[OrchestrationV2ThreadShell]) -> HashSet<String> {
    let archived: HashMap<&str, Option<DateTimeUtc>> = threads
        .iter()
        .map(|thread| (thread.id.as_str(), thread.archived_at))
        .collect();
    let goes_along = |thread: &&OrchestrationV2ThreadShell| {
        let lineage = &thread.lineage;
        let belongs = lineage.side_chat == Some(true)
            || lineage.relationship_to_parent == Some(Relationship::Subagent);
        let parent = lineage.parent_thread_id.as_ref();
        let parent = parent.and_then(|parent| archived.get(parent.as_str()));
        belongs && parent.is_some_and(|parent| thread.archived_at >= *parent)
    };
    let along = threads.iter().filter(goes_along);
    along.map(|thread| thread.id.as_str().to_owned()).collect()
}

/// One server in view.
pub struct Place<'a> {
    pub server: &'a str,
    /// Its name, when more than one server is in view.
    pub label: Option<&'a str>,
    pub archived: &'a Archived,
    /// Whether a thread is live again: brought back somewhere else.
    pub is_live: &'a dyn Fn(&str) -> bool,
}

/// A line of the page.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Project {
        server: String,
        id: String,
        title: String,
        place: Option<String>,
        folder: String,
        icon: Option<ProjectIconOverride>,
        /// The picture somebody chose in the folder.
        favicon: Option<String>,
    },
    Thread {
        server: String,
        id: String,
        title: String,
        archived_at: i64,
        created_at: i64,
        /// The last one of its project.
        last: bool,
    },
}

/// The lines for what is typed into the search, and how many threads there are without it.
#[must_use]
pub fn rows(places: &[Place<'_>], project: Option<&str>, query: &str) -> (Vec<Row>, usize) {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut rows = Vec::new();
    let mut total = 0;
    for place in places {
        for of in &place.archived.projects {
            if project.is_some_and(|project| project != of.id) {
                continue;
            }
            let title = of.title.to_lowercase();
            let mut found = Vec::new();
            for thread in place.archived.threads.get(&of.id).into_iter().flatten() {
                if (place.is_live)(&thread.id) {
                    continue;
                }
                total += 1;
                let matches = |word: &String| {
                    thread.folded.contains(word.as_str()) || title.contains(word.as_str())
                };
                if words.iter().all(matches) {
                    found.push(thread);
                }
            }
            if found.is_empty() {
                continue;
            }
            rows.push(Row::Project {
                server: place.server.to_owned(),
                id: of.id.clone(),
                title: of.title.clone(),
                place: place.label.map(str::to_owned),
                folder: of.folder.clone(),
                icon: of.icon.clone(),
                favicon: of.favicon.clone(),
            });
            let last = found.len() - 1;
            rows.extend(
                found
                    .into_iter()
                    .enumerate()
                    .map(|(index, thread)| Row::Thread {
                        server: place.server.to_owned(),
                        id: thread.id.clone(),
                        title: thread.title.clone(),
                        archived_at: thread.archived_at,
                        created_at: thread.created_at,
                        last: index == last,
                    }),
            );
        }
    }
    (rows, total)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::sidebar::sample::{HOUR, at, home};

    fn thread(id: &str, title: &str, archived_at: i64) -> Thread {
        Thread {
            id: id.to_owned(),
            title: title.to_owned(),
            folded: title.to_lowercase(),
            archived_at,
            created_at: 0,
        }
    }

    fn archived() -> Archived {
        let project = |id: &str, title: &str| Project {
            id: id.to_owned(),
            title: title.to_owned(),
            folder: String::new(),
            icon: None,
            favicon: None,
        };
        Archived {
            projects: vec![project("api", "Harbor API"), project("web", "Harbor web")],
            threads: HashMap::from([
                (
                    "api".to_owned(),
                    vec![
                        thread("b", "Nightly job", 2),
                        thread("a", "Split the worker", 1),
                    ],
                ),
                ("web".to_owned(), vec![thread("c", "Landing page", 3)]),
            ]),
        }
    }

    fn found(archived: &Archived, query: &str, live: &str) -> (Vec<String>, usize) {
        let place = Place {
            server: "pc",
            label: None,
            archived,
            is_live: &|id| id == live,
        };
        let (rows, total) = rows(&[place], None, query);
        let ids = rows.into_iter().map(|row| match row {
            Row::Project { id, .. } | Row::Thread { id, .. } => id,
        });
        (ids.collect(), total)
    }

    #[test]
    fn a_search_finds_words_of_the_thread_and_of_its_project() {
        let archived = archived();
        let ids = |query: &str| found(&archived, query, "").0;
        assert_eq!(ids(""), ["api", "b", "a", "web", "c"]);
        assert_eq!(ids("harbor PAGE"), ["web", "c"]);
        assert_eq!(ids("api"), ["api", "b", "a"]);
        assert!(ids("api page").is_empty());
        assert_eq!(found(&archived, "page", "").1, 3);
    }

    #[test]
    fn what_went_along_with_a_chat_has_no_line_of_its_own() {
        let (early, late) = (at(-2 * HOUR), at(-HOUR));
        let below = |parent: &str, more: Value| {
            let mut lineage = json!({ "parentThreadId": parent, "rootThreadId": "chat" });
            for (name, value) in more.as_object().unwrap() {
                lineage[name] = value.clone();
            }
            lineage
        };
        let subagent = || json!({ "relationshipToParent": "subagent" });
        let side_chat = json!({ "relationshipToParent": "fork", "sideChat": true });
        let fork = json!({ "relationshipToParent": "fork" });
        let server = home(&[
            ("chat", json!({ "archivedAt": late })),
            (
                "agent",
                json!({ "archivedAt": late, "lineage": below("chat", subagent()) }),
            ),
            (
                "its agent",
                json!({ "archivedAt": late, "lineage": below("agent", subagent()) }),
            ),
            (
                "side",
                json!({ "archivedAt": late, "lineage": below("chat", side_chat) }),
            ),
            (
                "fork",
                json!({ "archivedAt": late, "lineage": below("chat", fork) }),
            ),
            (
                "earlier",
                json!({ "archivedAt": early, "lineage": below("chat", subagent()) }),
            ),
            (
                "of a live one",
                json!({ "archivedAt": late, "lineage": below("gone", subagent()) }),
            ),
        ]);
        let threads = server.chats.threads.values();
        let archived = Archived::read(OrchestrationV2ArchivedShellSnapshot {
            schema_version: 1,
            snapshot_sequence: 1,
            projects: Vec::new(),
            threads: threads.map(|thread| (**thread).clone()).collect(),
            compact_shell: None,
            id_table: None,
        });
        let mut listed: Vec<&str> = (archived.threads.values().flatten())
            .map(|thread| thread.id.as_str())
            .collect();
        listed.sort_unstable();
        assert_eq!(listed, ["chat", "earlier", "fork", "of a live one"]);
    }

    #[test]
    fn a_thread_that_is_live_again_is_not_listed() {
        let archived = archived();
        assert_eq!(
            found(&archived, "", "c"),
            (vec!["api".into(), "b".into(), "a".into()], 2)
        );
    }
}
