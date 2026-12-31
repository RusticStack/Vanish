//! Finding files: by name, by content, by a path somebody wrote.

use nsh_core::prelude::*;
use vanish_client::contracts::{
    ProjectEntryKind, ProjectListEntriesInput, ProjectListEntriesResult,
    ProjectSearchContentsInput, ProjectSearchEntriesInput, methods,
};
use vanish_client::files::order::natural;
use vanish_client::files::{picture, search, wire};
use vanish_client::{FeedEvent, SaveStep, ServerKey};

use super::{Wanted, diagram, locate, resource, shared, small};
use crate::ask::ask;
use crate::live;

/// What the server gives and takes at most.
const FOUND: u64 = 200;
const LINES: u64 = 500;
const QUERY: usize = 256;
/// The clipboard gives no larger image back.
const COPIED: u64 = 48 * 1024 * 1024;

/// A path a search found.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FoundPath {
    pub path: SharedString,
    pub ignored: bool,
    /// The places of the letters that were looked for.
    pub hits: Vec<u32>,
}

/// What a search by name found.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FoundPaths {
    pub entries: Vec<FoundPath>,
    /// There are more than these.
    pub more: bool,
}

/// A part of a text.
#[derive(Debug, Clone, Copy, PartialEq, JsObject)]
pub struct HitRange {
    pub start: u32,
    pub end: u32,
}

/// A line that was found, cut around its first match when it is long.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TextHit {
    pub path: SharedString,
    /// From 1, as is the column of the first match.
    pub line: u32,
    pub column: u32,
    pub text: SharedString,
    pub ranges: Vec<HitRange>,
}

/// What a search by content found.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TextFound {
    pub hits: Vec<TextHit>,
    pub files: u32,
    /// There are more than these.
    pub more: bool,
    /// The expression could not be used: the text itself was looked for.
    pub failure: Option<SharedString>,
}

/// Where a written path leads.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Located {
    /// From the folder, or whole when it lies outside.
    pub path: SharedString,
    pub folder: bool,
}

/// An entry of a folder.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FolderEntry {
    pub path: SharedString,
    pub name: SharedString,
    pub folder: bool,
    pub ignored: bool,
}

/// What is in a folder.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FolderList {
    pub entries: Vec<FolderEntry>,
    /// There are more than these.
    pub more: bool,
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(super) async fn list(
    server: &ServerKey,
    folder: &str,
    path: &str,
) -> Result<ProjectListEntriesResult, String> {
    let input = ProjectListEntriesInput {
        cwd: folder.to_owned(),
        directory_path: Some(path.to_owned()),
    };
    ask::<methods::ProjectsListEntries>(server, &input).await
}

pub(super) async fn find(
    server: &ServerKey,
    folder: &str,
    query: &str,
) -> Result<ProjectListEntriesResult, String> {
    let input = ProjectSearchEntriesInput {
        cwd: folder.to_owned(),
        query: query.trim().chars().take(QUERY).collect(),
        limit: FOUND,
        kind: Some(ProjectEntryKind::File),
        image_only: None,
    };
    ask::<methods::ProjectsSearchEntries>(server, &input).await
}

/// Files of a folder.
#[module]
pub struct Files;

#[module]
impl Files {
    /// Files whose path has the letters of a text.
    pub async fn find(server: String, folder: String, query: String) -> Result<FoundPaths, String> {
        let answer = find(&ServerKey::new(server), &folder, &query).await?;
        let entries = wire::entries(answer.entries)
            .into_iter()
            .map(|entry| FoundPath {
                hits: search::letters(&entry.path, &query),
                path: shared(&entry.path),
                ignored: entry.ignored,
            });
        Ok(FoundPaths {
            entries: entries.collect(),
            more: answer.truncated,
        })
    }

    /// Lines with a text in them.
    pub async fn find_text(
        server: String,
        folder: String,
        text: String,
        match_case: bool,
        word: bool,
        regex: bool,
    ) -> Result<TextFound, String> {
        let input = ProjectSearchContentsInput {
            cwd: folder,
            query: text.chars().take(QUERY).collect(),
            limit: LINES,
            case_sensitive: match_case,
            whole_word: word,
            use_regex: regex,
        };
        let answer =
            ask::<methods::ProjectsSearchContents>(&ServerKey::new(server), &input).await?;
        let mut files: Vec<&str> = answer.matches.iter().map(|hit| hit.path.as_str()).collect();
        files.dedup();
        let files = small(files.len());
        let hits = answer.matches.iter().map(|hit| {
            let ranges: Vec<(u64, u64)> = hit
                .match_ranges
                .iter()
                .map(|range| (range.start, range.end))
                .collect();
            let shown = search::excerpt(&hit.line_content, &ranges);
            TextHit {
                path: shared(&hit.path),
                line: u32::try_from(hit.line_number).unwrap_or(u32::MAX),
                column: ranges
                    .first()
                    .map_or(1, |(start, _)| u32::try_from(start + 1).unwrap_or(1)),
                text: shared(shown.text),
                ranges: shown
                    .ranges
                    .into_iter()
                    .map(|(start, end)| HitRange { start, end })
                    .collect(),
            }
        });
        Ok(TextFound {
            hits: hits.collect(),
            files,
            more: answer.truncated,
            failure: answer.regex_fallback_error.map(shared),
        })
    }

    /// Finds the file or folder a written path means: where it says, else the only file that ends
    /// like it, here, in another project, or where the chat's agent went. Null when there is none.
    pub async fn locate(
        server: String,
        folder: String,
        path: String,
        thread: Option<String>,
    ) -> Result<Option<Located>, String> {
        let server = ServerKey::new(server);
        locate::locate(&server, &folder, &path, thread.as_deref()).await
    }

    /// Saves a copy of a file at a path the user chose.
    pub async fn save(
        server: String,
        folder: String,
        path: String,
        target: String,
    ) -> Result<(), String> {
        let Some(client) = live::client() else {
            return Ok(());
        };
        let mut steps = client.save_asset(
            ServerKey::new(server),
            resource(&folder, &path, Wanted::Bytes)?,
            target.into(),
        );
        while let Some(step) = steps.next().await {
            match step {
                FeedEvent::Value(SaveStep::Saved) => return Ok(()),
                FeedEvent::Failed(error) => return Err(error.to_string()),
                _ => {}
            }
        }
        Err("The connection to the server was lost.".to_owned())
    }

    /// What is in a folder: folders first.
    pub async fn list(server: String, folder: String, path: String) -> Result<FolderList, String> {
        let answer = list(&ServerKey::new(server), &folder, &path).await?;
        let mut entries = wire::entries(answer.entries);
        entries.sort_by(|a, b| {
            b.folder
                .cmp(&a.folder)
                .then_with(|| natural(&a.path, &b.path))
        });
        let entries = entries.iter().map(|entry| FolderEntry {
            path: shared(&entry.path),
            name: shared(name(&entry.path)),
            folder: entry.folder,
            ignored: entry.ignored,
        });
        Ok(FolderList {
            entries: entries.collect(),
            more: answer.truncated,
        })
    }

    /// Where a file can be loaded from, for a while.
    pub async fn url(server: String, folder: String, path: String) -> Result<String, String> {
        super::address(&ServerKey::new(server), &folder, &path, Wanted::View).await
    }

    /// An image file as an address that has all of it, which the clipboard takes.
    pub async fn picture(server: String, folder: String, path: String) -> Result<String, String> {
        let bytes = super::bytes_up_to(&ServerKey::new(server), &folder, &path, COPIED).await?;
        let bytes = bytes.ok_or("This image is too large to copy.")?;
        let kind = picture::clipboard_kind(&bytes)
            .ok_or("Only PNG, JPEG, GIF and WebP pictures can be copied.")?;
        blocking(move || super::as_url(kind, &bytes))
            .await
            .map_err(|error| error.to_string())
    }

    /// Puts a file of this computer on the clipboard: the file itself, not its path or its text.
    pub async fn copy(path: String) -> Result<(), String> {
        let copied = blocking(move || super::clipboard::copy(path.as_ref())).await;
        copied.map_err(|error| error.to_string())?
    }

    /// A Mermaid diagram as an image. The error says why there is none.
    pub async fn diagram(source: String) -> Result<String, String> {
        blocking(move || diagram::draw(&source))
            .await
            .map_err(|error| error.to_string())?
    }
}
