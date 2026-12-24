//! Where a path that somebody wrote in a chat leads. `vanish_client::files::links` compares; the
//! questions to the server are here.

use std::future::poll_fn;
use std::task::Poll;

use vanish_client::contracts::{
    FilesystemEntryMetadataKind as Kind, FilesystemGetMetadataInput,
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2TurnItem as Item, methods,
};
use vanish_client::files::links::{self, Found};
use vanish_client::files::{paths, wire};
use vanish_client::{ChatKey, ServerKey};

use super::search::{Located, find, list};
use super::shared;
use crate::ask::ask;
use crate::{git, live};

/// Each search walks a tree, and the latest folder mostly has the file.
const SEARCHED: usize = 4;

pub async fn locate(
    server: &ServerKey,
    folder: &str,
    path: &str,
    thread: Option<&str>,
) -> Result<Option<Located>, String> {
    let Some(inside) = paths::inside(folder, path) else {
        // Outside only a folder can be told from a file: it can be listed.
        return Ok(Some(Located {
            path: shared(path),
            folder: list(server, path, "").await.is_ok(),
            outside: true,
        }));
    };
    let here = |path: &str, folder: bool| Located {
        path: shared(path),
        folder,
        outside: false,
    };
    if inside.is_empty() {
        return Ok(Some(here("", true)));
    }
    let above = inside.rsplit_once('/').map_or("", |(above, _)| above);
    if let Ok(answer) = list(server, folder, above).await {
        let mut entries = wire::entries(answer.entries).into_iter();
        if let Some(entry) = entries.find(|entry| entry.path == inside) {
            return Ok(Some(here(&entry.path, entry.folder)));
        }
    }
    let own = look_for(server, folder.to_owned(), path).await?;
    if let Some(file) = links::pick(path, &own) {
        return Ok(Some(here(file, false)));
    }
    let away = |whole: String| match paths::inside(folder, &whole) {
        Some(inside) => here(&inside, false),
        None => Located {
            path: shared(whole),
            folder: false,
            outside: true,
        },
    };
    let mut found = vec![own];
    if links::query(path, folder).is_some() {
        let others = other_projects(server, folder).into_iter();
        let others = all(others.map(|root| look_for(server, root, path))).await;
        found.extend(others.into_iter().flatten());
        if let Some(whole) = links::pick_everywhere(path, &found) {
            return Ok(Some(away(whole)));
        }
    }
    if !paths::is_absolute(path)
        && let Some(thread) = thread
        && let Some(whole) = where_its_agent_went(server, folder, path, &inside, thread).await
    {
        return Ok(Some(away(whole)));
    }
    Ok(links::pick_any_case(path, &found).map(away))
}

/// Waits for all of them at once.
async fn all<F: Future>(questions: impl Iterator<Item = F>) -> Vec<F::Output> {
    let mut open: Vec<_> = questions
        .map(|question| (Box::pin(question), None))
        .collect();
    poll_fn(|context| {
        let mut waits = false;
        for (question, answer) in &mut open {
            if answer.is_none() {
                match question.as_mut().poll(context) {
                    Poll::Ready(value) => *answer = Some(value),
                    Poll::Pending => waits = true,
                }
            }
        }
        if waits {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    open.into_iter().filter_map(|(_, answer)| answer).collect()
}

async fn look_for(server: &ServerKey, root: String, path: &str) -> Result<Found, String> {
    let files = match links::query(path, &root) {
        Some(query) => {
            let answer = find(server, &root, &query).await?;
            let entries = wire::entries(answer.entries).into_iter();
            entries
                .filter(|entry| !entry.folder)
                .map(|entry| entry.path.to_string())
                .collect()
        }
        None => Vec::new(),
    };
    Ok(Found { root, files })
}

fn other_projects(server: &ServerKey, folder: &str) -> Vec<String> {
    let mut folders = git::project_folders(server);
    folders.retain(|other| paths::inside(folder, other).is_none_or(|inside| !inside.is_empty()));
    folders
}

/// A file where the agent of the chat, or the agents it had started, worked.
async fn where_its_agent_went(
    server: &ServerKey,
    folder: &str,
    path: &str,
    inside: &str,
    thread: &str,
) -> Option<String> {
    for roots in [
        visited(server, folder, thread).unwrap_or_default(),
        worktrees(server, thread).unwrap_or_default(),
    ] {
        let mut roots = roots;
        roots.retain(|root| paths::inside(folder, root).is_none_or(|inside| !inside.is_empty()));
        if roots.is_empty() {
            continue;
        }
        let paths: Vec<String> = roots
            .iter()
            .map(|root| paths::within(root, inside))
            .collect();
        let input = FilesystemGetMetadataInput {
            paths: paths.clone(),
        };
        let known = ask::<methods::FilesystemGetMetadata>(server, &input).await;
        let entries = known.map(|known| known.entries).unwrap_or_default();
        let mut files = paths.into_iter().zip(entries);
        let file = files.find(|(_, entry)| {
            let kind = entry.as_ref().map(|entry| &entry.kind);
            kind == Some(&Kind::File)
        });
        if let Some((path, _)) = file {
            return Some(path);
        }
        if !links::is_name(path) {
            continue;
        }
        for root in roots.into_iter().take(SEARCHED) {
            let Ok(found) = look_for(server, root, path).await else {
                continue;
            };
            if let Some(file) = links::pick(path, &found) {
                return Some(paths::within(&found.root, file));
            }
        }
    }
    None
}

/// The folders its commands went to, the latest first.
fn visited(server: &ServerKey, folder: &str, thread: &str) -> Option<Vec<String>> {
    let chat = live::client()?.chat(&ChatKey::new(server.clone(), thread))?;
    let data = chat.data.as_deref()?;
    let commands = data.timeline().rev().filter_map(|(_, item)| match item {
        Item::CommandExecution(command) => Some(command.input.as_str()),
        _ => None,
    });
    Some(links::gone_to(commands, folder))
}

/// The worktrees of the agents it started, the latest first.
fn worktrees(server: &ServerKey, thread: &str) -> Option<Vec<String>> {
    let server = live::client()?.server(server)?;
    let mut below: Vec<_> = server
        .chats
        .threads
        .values()
        .filter(|chat| {
            let lineage = &chat.lineage;
            let parent = lineage.parent_thread_id.as_ref();
            lineage.relationship_to_parent == Some(Relationship::Subagent)
                && parent.is_some_and(|parent| parent.as_str() == thread)
        })
        .filter_map(|chat| Some((chat.created_at.epoch_millis(), chat.worktree_path.clone()?)))
        .collect();
    below.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut folders: Vec<String> = below.into_iter().map(|(_, path)| path).collect();
    folders.truncate(links::AT_ONCE);
    Some(folders)
}
