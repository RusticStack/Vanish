//! What the page of a project shows and sends: its folders, its icon, its commands for worktrees.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};
use unicode_segmentation::UnicodeSegmentation;
use vanish_contracts::{
    ProjectMutation, WorkspaceFolder, WorkspaceFolderState, WorkspaceScanFoldersResult,
    WorkspaceScannedFolderSource, WorktreeLayoutCommandKind,
};

/// Longest name of a folder, in UTF-16 units.
const LONGEST_NAME: usize = 128;

/// A folder that belongs to a project or could.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: String,
    /// Below the project's own folder when it is inside.
    pub shown: String,
    pub name: String,
    pub state: WorkspaceFolderState,
    /// The project's own folder, or one found inside it: there as long as it is on the disk.
    pub fixed: bool,
    /// Named by the project's workspace file and not added.
    pub offered: bool,
}

/// The project's own folder, the ones that belong to it, then those its workspace file names.
#[must_use]
pub fn folders(
    root: &str,
    listed: Vec<WorkspaceFolder>,
    scan: WorkspaceScanFoldersResult,
) -> Vec<Folder> {
    let state = |git: bool| {
        if git {
            WorkspaceFolderState::Git
        } else {
            WorkspaceFolderState::Plain
        }
    };
    let mut all = vec![Folder {
        path: root.to_owned(),
        shown: ".".to_owned(),
        name: name(root),
        state: state(scan.is_git_repository),
        fixed: true,
        offered: false,
    }];
    all.extend(listed.into_iter().map(|folder| Folder {
        shown: shown(&folder.path, root),
        path: folder.path,
        name: folder.name,
        state: folder.state,
        fixed: folder.discovered == Some(true),
        offered: false,
    }));
    for folder in scan.folders {
        if folder.source != WorkspaceScannedFolderSource::CodeWorkspace
            || all.iter().any(|known| same(&known.path, &folder.path))
        {
            continue;
        }
        all.push(Folder {
            shown: shown(&folder.path, root),
            path: folder.path,
            name: folder.name,
            state: state(folder.is_git_repository),
            fixed: false,
            offered: true,
        });
    }
    all
}

fn separator(path: &str) -> char {
    let windows = path.contains('\\') || path.as_bytes().get(1) == Some(&b':');
    if windows { '\\' } else { '/' }
}

/// With one kind of separator and none at the end; drives do not tell letter cases apart.
fn plain(path: &str) -> String {
    let windows = separator(path) == '\\';
    let path = path.replace('\\', "/");
    let path = path.trim_end_matches('/');
    if windows {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
}

fn same(a: &str, b: &str) -> bool {
    plain(a) == plain(b)
}

fn shown(path: &str, root: &str) -> String {
    let inside = plain(path)
        .strip_prefix(&plain(root))
        .is_some_and(|rest| rest.starts_with('/'));
    if !inside {
        return path.to_owned();
    }
    let depth = plain(root).split('/').count();
    let path = path.replace('\\', "/");
    path.split('/').skip(depth).collect::<Vec<_>>().join("/")
}

/// The last part of a path, as long as a folder's name may be.
#[must_use]
pub fn name(path: &str) -> String {
    let last = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .trim();
    let mut length = 0;
    let kept: String = last
        .chars()
        .take_while(|letter| {
            length += letter.len_utf16();
            length <= LONGEST_NAME
        })
        .collect();
    let kept = kept.trim_end();
    if kept.is_empty() { path } else { kept }.to_owned()
}

/// The folder that holds this one, with a separator at its end; none above a drive or the root.
#[must_use]
pub fn above(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let at = trimmed.rfind(['/', '\\'])?;
    // A share is a root of its own.
    if let Some(share) = trimmed.strip_prefix(r"\\")
        && share.matches('\\').count() < 2
    {
        return None;
    }
    Some(trimmed[..=at].to_owned())
}

/// The path with a separator at its end, which asks for what is in the folder.
#[must_use]
pub fn inside(path: &str) -> String {
    if path.ends_with(['/', '\\']) {
        path.to_owned()
    } else {
        format!("{path}{}", separator(path))
    }
}

/// Changes what a project says about itself. `change` holds the fields that change.
///
/// # Errors
/// When a field is not one the server takes.
pub fn update(project: &str, change: Map<String, Value>) -> Result<ProjectMutation, String> {
    let mut mutation = json!({
        "type": "project.update", "commandId": crate::new_id(), "projectId": project,
    });
    if let Value::Object(mutation) = &mut mutation {
        mutation.extend(change);
    }
    read(mutation)
}

/// Deletes a project with its threads. Refused when the server has a thread that is not among
/// `threads`, which the user saw at `sequence`.
///
/// # Errors
/// When an id is not one the server takes.
pub fn delete<'a>(
    project: &str,
    threads: impl Iterator<Item = &'a str>,
    sequence: u64,
) -> Result<ProjectMutation, String> {
    read(json!({
        "type": "project.delete", "commandId": crate::new_id(), "projectId": project, "force": true,
        "expectedThreadIds": threads.collect::<Vec<_>>(), "snapshotSequence": sequence,
    }))
}

fn read(mutation: Value) -> Result<ProjectMutation, String> {
    serde_json::from_value(mutation).map_err(|error| error.to_string())
}

/// How a project's icon is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Symbol,
    Emoji,
    Letters,
}

/// The icon as the server takes it.
///
/// # Errors
/// When the letters or the emoji are none.
pub fn icon(mark: Mark, value: &str, color: Option<&str>) -> Result<Value, String> {
    if let Some(problem) = icon_problem(mark, value) {
        return Err(problem.to_owned());
    }
    let value = value.trim();
    let color = color.unwrap_or("gray");
    Ok(match mark {
        Mark::Symbol => json!({ "kind": "lucide", "name": value, "color": color }),
        Mark::Emoji => json!({ "kind": "emoji", "emoji": first_emoji(value) }),
        Mark::Letters => {
            json!({ "kind": "monogram", "text": value.to_uppercase(), "color": color })
        }
    })
}

/// What is wrong with typed letters or a typed emoji.
#[must_use]
pub fn icon_problem(mark: Mark, value: &str) -> Option<&'static str> {
    let value = value.trim();
    match mark {
        Mark::Letters if !(1..=2).contains(&value.graphemes(true).count()) => {
            Some("Enter one or two letters.")
        }
        Mark::Emoji if first_emoji(value).is_none() => Some("Enter one emoji."),
        _ => None,
    }
}

fn first_emoji(value: &str) -> Option<&str> {
    static EMOJI: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"\p{Extended_Pictographic}|\p{Regional_Indicator}|\u{20E3}").ok()
    });
    let first = value.trim().graphemes(true).next()?;
    EMOJI.as_ref()?.is_match(first).then_some(first)
}

/// What a command of the project's file is for.
#[must_use]
pub fn layout_words(kind: WorktreeLayoutCommandKind) -> (&'static str, &'static str) {
    match kind {
        WorktreeLayoutCommandKind::Create => {
            ("Create command", "Runs instead of Git to make a worktree.")
        }
        WorktreeLayoutCommandKind::Remove => (
            "Remove command",
            "Runs instead of Git to remove a worktree.",
        ),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_inside_the_project_is_shown_below_it_and_others_whole() {
        assert_eq!(shown("/work/api/clients/js", "/work/api"), "clients/js");
        assert_eq!(shown("/work/api-docs", "/work/api"), "/work/api-docs");
        assert_eq!(
            shown(r"C:\Work\api\clients\js", r"c:\work\api\"),
            "clients/js"
        );
        assert_eq!(shown(r"D:\api", r"C:\work"), r"D:\api");
    }

    #[test]
    fn folders_lead_up_to_the_root_and_no_further() {
        assert_eq!(above("/work/api").as_deref(), Some("/work/"));
        assert_eq!(above("/work/").as_deref(), Some("/"));
        assert_eq!(above("/"), None);
        assert_eq!(above(r"C:\work").as_deref(), Some(r"C:\"));
        assert_eq!(above(r"C:\"), None);
        assert_eq!(above(r"\\nas\work"), None);
        assert_eq!(inside(r"C:\work"), r"C:\work\");
        assert_eq!(name(r"C:\work\api\"), "api");
    }

    #[test]
    fn a_workspace_file_offers_only_what_is_not_there_yet() {
        let listed = serde_json::from_value(json!([
            { "name": "docs", "path": "/work/docs", "state": "plain" },
            { "name": "js", "path": "/work/api/js", "state": "git", "discovered": true },
        ]))
        .unwrap();
        let scanned = |name: &str, source: &str| {
            json!({
                "name": name, "path": format!("/work/{name}"), "isGitRepository": true, "source": source,
            })
        };
        let scan = serde_json::from_value(json!({
            "workspaceRoot": "/work/api", "isGitRepository": true, "codeWorkspaceFile": null,
            "folders": [
                scanned("docs", "code-workspace"),
                scanned("web", "code-workspace"),
                scanned("api/js", "child"),
            ],
        }));
        let folders = folders("/work/api", listed, scan.unwrap());
        let seen: Vec<_> = folders
            .iter()
            .map(|folder| (folder.shown.as_str(), folder.fixed, folder.offered))
            .collect();
        assert_eq!(
            seen,
            [
                (".", true, false),
                ("/work/docs", false, false),
                ("js", true, false),
                ("/work/web", false, true),
            ]
        );
    }

    #[test]
    fn letters_and_emoji_are_checked_as_people_see_them() {
        assert_eq!(icon_problem(Mark::Letters, "ab"), None);
        assert!(icon_problem(Mark::Letters, "abc").is_some());
        assert!(icon_problem(Mark::Letters, " ").is_some());
        assert_eq!(icon_problem(Mark::Emoji, "👩‍💻"), None);
        assert!(icon_problem(Mark::Emoji, "x").is_some());
        assert_eq!(
            icon(Mark::Emoji, "🇩🇪 flag", None).unwrap(),
            json!({ "kind": "emoji", "emoji": "🇩🇪" })
        );
    }
}
