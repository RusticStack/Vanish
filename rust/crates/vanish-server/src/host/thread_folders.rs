//! The tracked folders a thread reaches besides its own.

use std::path::Path;

use vanish_contracts::TaskFolder;
use vanish_core::model::ProjectRecord;
use vanish_workspace::folders::{self, ThreadFolder};
use vanish_workspace::git::Git;
use vanish_workspace::paths;

#[derive(Debug, Default)]
pub(crate) struct ThreadFolders {
    pub(crate) folders: Vec<ThreadFolder>,
    /// Those outside the thread's own folder, which an agent needs granted. Both spellings:
    /// agents are told the stored path, sandboxes check the real one.
    pub(crate) extra_roots: Vec<String>,
}

fn real(path: &str) -> String {
    paths::real_path(path).unwrap_or_else(|_| path.to_owned())
}

fn grants(folders: Vec<ThreadFolder>, own: &str) -> ThreadFolders {
    let own = real(own);
    let mut extra_roots: Vec<String> = Vec::new();
    for folder in &folders {
        let real = real(&folder.path);
        if !paths::is_within_real(&own, &real) {
            for root in [folder.path.clone(), real] {
                if !extra_roots.contains(&root) {
                    extra_roots.push(root);
                }
            }
        }
    }
    ThreadFolders {
        folders,
        extra_roots,
    }
}

/// A thread in a task folder reaches that folder's worktrees; one in a single worktree reaches
/// none, since the project's checkouts are shared.
pub(crate) fn of_thread(
    git: &dyn Git,
    home: &str,
    project: Option<&ProjectRecord>,
    worktree: Option<&str>,
    task_folder: Option<&TaskFolder>,
) -> ThreadFolders {
    let tracked = |project: &ProjectRecord| {
        folders::merge(
            folders::discover(&project.workspace_root, home),
            &project.tracked_folders,
        )
    };
    let Some(worktree) = worktree else {
        let Some(project) = project else {
            return ThreadFolders::default();
        };
        let found = folders::classify(git, tracked(project))
            .into_iter()
            .filter(|folder| folder.state != vanish_contracts::WorkspaceFolderState::Missing)
            .map(|folder| ThreadFolder {
                is_git_repository: folder.state == vanish_contracts::WorkspaceFolderState::Git,
                name: folder.name,
                path: folder.path,
                repository_path: None,
            })
            .collect();
        return grants(found, &project.workspace_root);
    };
    let Some(task_folder) = task_folder else {
        return ThreadFolders::default();
    };
    let mut found: Vec<ThreadFolder> = task_folder
        .repositories
        .iter()
        .map(|repository| ThreadFolder {
            name: repository.name.clone(),
            path: repository.worktree_path.clone(),
            is_git_repository: true,
            repository_path: Some(repository.repository_path.clone()),
        })
        .collect();
    if let Some(project) = project {
        let cwd = real(worktree);
        let later = checked_out_since(&cwd, task_folder, tracked(project));
        found.extend(later);
    }
    grants(found, worktree)
}

/// Tracked repositories an agent checked out where the task folder would have put them, after it
/// was laid out. Only those inside the thread's own folder count: they need no grant.
fn checked_out_since(
    cwd: &str,
    task_folder: &TaskFolder,
    tracked: Vec<vanish_contracts::ProjectTrackedFolder>,
) -> Vec<ThreadFolder> {
    let recorded = |path: &str| {
        task_folder
            .repositories
            .iter()
            .any(|known| known.repository_path == path || known.worktree_path == path)
    };
    tracked
        .into_iter()
        .filter_map(|folder| {
            if recorded(&folder.path) {
                return None;
            }
            let relative = paths::relative_within(&task_folder.anchor, &folder.path)?;
            let checkout = paths::join(&task_folder.root, &relative);
            if recorded(&checkout) || !Path::new(&checkout).join(".git").exists() {
                return None;
            }
            let real = real(&checkout);
            (real != cwd && paths::is_within_real(cwd, &real)).then_some(ThreadFolder {
                name: folder.name,
                path: checkout,
                is_git_repository: true,
                repository_path: Some(folder.path),
            })
        })
        .collect()
}

/// The submodules inside the thread's own folder and the repositories it reaches. They are
/// reviewed like them but never granted or announced.
pub(crate) fn submodules(
    project: Option<&ProjectRecord>,
    worktree: Option<&str>,
    folders: &[ThreadFolder],
) -> Vec<ThreadFolder> {
    // A worktree can outlive its project's record: its submodules are then named by where they are.
    let project_root = project.map(|project| project.workspace_root.as_str());
    let Some(root) = worktree.or(project_root) else {
        return Vec::new();
    };
    let own = (root.to_owned(), project_root.unwrap_or(root).to_owned());
    let reached = folders
        .iter()
        .filter(|folder| folder.is_git_repository)
        .map(|folder| {
            let identity = folder.repository_path.as_ref().unwrap_or(&folder.path);
            (folder.path.clone(), identity.clone())
        });
    folders::thread_submodules(&std::iter::once(own).chain(reached).collect::<Vec<_>>())
}
