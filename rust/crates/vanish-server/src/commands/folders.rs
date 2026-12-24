//! Which project a word on the command line means: its id, or a folder of it.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;
use vanish_contracts::{ProjectId, ProjectTrackedFolder};
use vanish_git::{Git, GitCommand, GitOptions};
use vanish_workspace::paths;

use super::Failure;
use super::link::home;
use super::tools::Tools;

const PAGE: u64 = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Project {
    pub(super) id: ProjectId,
    pub(super) title: String,
    pub(super) workspace_root: String,
    #[serde(default)]
    pub(super) archived_at: Option<String>,
    #[serde(default)]
    pub(super) tracked_folders: Vec<ProjectTrackedFolder>,
    /// What only a reader of the JSON wants.
    #[serde(flatten)]
    rest: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    projects: Vec<Project>,
    next_cursor: Option<u64>,
}

pub(super) async fn projects(tools: &Tools) -> Result<Vec<Project>, Failure> {
    let mut projects = Vec::new();
    let mut cursor = Some(0);
    while let Some(from) = cursor {
        let page = json!({ "cursor": from, "limit": PAGE });
        let page: Page = tools.call("vanish_project_list", page).await?;
        projects.extend(page.projects);
        cursor = page.next_cursor;
    }
    Ok(projects)
}

/// A path as it was typed, from the folder this runs in.
pub(super) fn typed(path: &str) -> Result<String, Failure> {
    let path = paths::expand_home(path, &home()?.to_string_lossy());
    paths::absolute(&path).map_err(|error| Failure::new(format!("{path}: {error}")))
}

/// Links resolved, or the path itself when it is not there any more.
pub(super) fn real(path: &str) -> String {
    paths::real_path(path).unwrap_or_else(|_| path.to_owned())
}

fn same(left: &str, right: &str) -> bool {
    paths::relative_within(left, right).is_some_and(|rest| rest.is_empty())
}

/// The project with this id or exactly this folder, which may be gone.
pub(super) fn named(projects: &[Project], name: &str) -> Result<Option<Project>, Failure> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Failure::new("Name a project by its id or its folder."));
    }
    if let Some(project) = projects.iter().find(|project| project.id.as_str() == name) {
        return Ok(Some(project.clone()));
    }
    let typed = typed(name)?;
    let written = projects
        .iter()
        .find(|project| same(&project.workspace_root, &typed));
    if let Some(project) = written {
        return Ok(Some(project.clone()));
    }
    let folder = real(&typed);
    let found = projects
        .iter()
        .filter(|project| real(&project.workspace_root) == folder);
    one_of(found.collect(), name, "the folder of")
}

fn one_of(found: Vec<&Project>, name: &str, place: &str) -> Result<Option<Project>, Failure> {
    match found.as_slice() {
        [] => Ok(None),
        [project] => Ok(Some((*project).clone())),
        several => {
            let several = several
                .iter()
                .map(|project| format!("{} ({})", project.title, project.id));
            Err(Failure::new(format!(
                "'{name}' is {place} several projects: {}. Pass a project id instead.",
                several.collect::<Vec<_>>().join(", ")
            )))
        }
    }
}

/// The projects whose folder contains `path` and lies deepest.
fn deepest<'a>(roots: &[(&'a Project, String)], path: &str) -> Vec<&'a Project> {
    let around = || {
        roots
            .iter()
            .filter(|(_, root)| paths::is_within_real(root, path))
    };
    let depth = around()
        .map(|(_, root)| root.len())
        .max()
        .unwrap_or_default();
    around()
        .filter(|(_, root)| root.len() == depth)
        .map(|(project, _)| *project)
        .collect()
}

/// The folders of a repository's main checkout and its worktrees.
async fn checkouts(folder: &str) -> Vec<String> {
    let git = Git::new(GitOptions {
        ceiling_directory: None,
        env: Vec::new(),
    });
    let list = async |args: &[&str]| {
        let command = GitCommand::new("cli.checkouts", folder)
            .args(["worktree", "list", "--porcelain"])
            .args(args)
            .allow_failure();
        let output = git.run(command, &CancellationToken::new()).await.ok()?;
        (output.exit_code == 0).then_some(output.stdout)
    };
    // Git before 2.36 refuses `-z` here.
    let listed = match list(&["-z"]).await {
        Some(listed) => listed,
        None => list(&[]).await.unwrap_or_default().replace('\n', "\0"),
    };
    let usable = |fields: &&str| {
        !fields
            .split('\0')
            .any(|field| field == "bare" || field.starts_with("prunable"))
    };
    listed
        .split("\0\0")
        .filter(usable)
        .filter_map(|fields| fields.split('\0').next()?.strip_prefix("worktree "))
        .map(real)
        .collect()
}

/// The project a path belongs to: the one whose folder is around it, else the one whose
/// repository the path is a worktree of, else the one that also covers the folder.
pub(super) async fn containing(projects: &[Project], name: &str) -> Result<Project, Failure> {
    let unknown = || {
        Failure::new(format!(
            "No Vanish project matches '{name}'. Pass a project id or a path inside a project."
        ))
    };
    if let Some(project) = named(projects, name)? {
        return Ok(project);
    }
    let path = paths::real_path(&typed(name)?).map_err(|_| unknown())?;
    let roots: Vec<(&Project, String)> = projects
        .iter()
        .map(|project| (project, real(&project.workspace_root)))
        .collect();
    if let [project, ..] = deepest(&roots, &path).as_slice() {
        return Ok((*project).clone());
    }

    let folder = match Path::new(&path).is_file() {
        true => paths::parent(&path),
        false => path.clone(),
    };
    let checkouts = checkouts(&folder).await;
    let around = checkouts
        .iter()
        .filter(|root| paths::is_within_real(root, &path));
    if let Some(own) = around.max_by_key(|root| root.len()) {
        let below = paths::relative_within(own, &path).unwrap_or_default();
        let mut found: Vec<&Project> = Vec::new();
        for other in checkouts.iter().filter(|other| *other != own) {
            for project in deepest(&roots, &paths::join(other, &below)) {
                if !found.iter().any(|known| known.id == project.id) {
                    found.push(project);
                }
            }
        }
        if let Some(project) = one_of(found, name, "in a git worktree shared by")? {
            return Ok(project);
        }
    }

    let tracked = projects.iter().flat_map(|project| {
        let added = project.tracked_folders.iter();
        let added = added.filter(|folder| folder.discovered != Some(true));
        added.map(move |folder| (project, real(&folder.path)))
    });
    let mut found = deepest(&tracked.collect::<Vec<_>>(), &path);
    found.dedup_by_key(|project| &project.id);
    one_of(found, name, "in a folder tracked by")?.ok_or_else(unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, root: &Path, tracked: &[&Path]) -> Project {
        let folder = |path: &&Path| ProjectTrackedFolder {
            path: paths::text(path),
            name: "folder".to_owned(),
            discovered: None,
        };
        Project {
            id: ProjectId::new(id).unwrap(),
            title: format!("Project {id}"),
            workspace_root: paths::text(root),
            archived_at: None,
            tracked_folders: tracked.iter().map(folder).collect(),
            rest: Map::new(),
        }
    }

    fn git(folder: &Path, args: &[&str]) {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(done.status.success(), "git {args:?}: {done:?}");
    }

    #[tokio::test]
    async fn a_project_is_found_by_id_folder_worktree_and_tracked_folder() {
        let temporary = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temporary.path()).unwrap();
        let folder = |name: &str| root.join(name);
        for name in ["repo/src/deep", "repo/nested", "aside/part", "other"] {
            std::fs::create_dir_all(folder(name)).unwrap();
        }
        std::fs::write(folder("repo/src/file.txt"), "x").unwrap();
        git(&folder("repo"), &["init", "-q"]);
        git(&folder("repo"), &["add", "."]);
        git(&folder("repo"), &["commit", "-qm", "first"]);
        let tree = paths::text(&folder("tree"));
        git(&folder("repo"), &["worktree", "add", "-q", &tree]);

        let projects = [
            project("one", &folder("repo"), &[&folder("aside")]),
            project("two", &folder("repo/nested"), &[]),
            project("gone", &folder("gone"), &[]),
        ];
        let found = async |name: &str| containing(&projects, name).await;
        let at = |name: &str| paths::text(&folder(name));
        for (name, id) in [
            ("two".to_owned(), "two"),
            (at("repo"), "one"),
            (at("repo/src/deep"), "one"),
            (at("repo/src/file.txt"), "one"),
            (at("repo/nested"), "two"),
            (at("tree"), "one"),
            (at("tree/src/file.txt"), "one"),
            (at("aside/part"), "one"),
            (at("gone"), "gone"),
        ] {
            assert_eq!(found(&name).await.unwrap().id.as_str(), id, "{name}");
        }
        for name in [at("other"), at("repo/not-there"), "unknown-id".to_owned()] {
            let error = found(&name).await.unwrap_err().says;
            assert!(
                error.starts_with("No Vanish project matches"),
                "{name}: {error}"
            );
        }
        let twice = [
            project("one", &folder("other"), &[&folder("aside")]),
            project("two", &folder("gone"), &[&folder("aside")]),
        ];
        let error = containing(&twice, &at("aside")).await.unwrap_err().says;
        assert!(
            error.contains("tracked by several projects: Project one (one), Project two (two)"),
            "{error}"
        );
    }
}
