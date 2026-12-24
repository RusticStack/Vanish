//! Answers that several screens share: a project's repositories, a chat's own folder, what a new
//! worktree starts from. Each is asked for when a screen needs it and kept.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::thread::LocalKey;

use vanish_client::ServerKey;
use vanish_client::contracts::{
    ProjectId, ThreadEnvMode, VcsListRefsInput, WorkspaceListFoldersInput,
    WorkspaceTaskFolderInput, methods,
};
use vanish_client::git::branches::{self, Ref};
use vanish_client::git::repositories::{OwnFolder, Tracked};
use vanish_client::git::wire;

use super::ask::ask;
use super::folders::{self, Folder};
use super::{views, world};
use crate::settings::project_file::{self, ProjectFile};

/// What is known of an answer.
#[derive(Debug, Clone)]
pub struct Known<T> {
    pub value: Option<T>,
    /// The first answer is on its way.
    pub loading: bool,
}

struct Entry<T> {
    value: Option<T>,
    failed: bool,
    loading: bool,
    /// What the question depended on when it was asked. None: ask again.
    mark: Option<String>,
}

type Kept<K, T> = RefCell<HashMap<K, Entry<T>>>;

thread_local! {
    static TRACKED: Kept<(ServerKey, String), Vec<Tracked>> = RefCell::new(HashMap::new());
    static OWN: Kept<Folder, Option<OwnFolder>> = RefCell::new(HashMap::new());
    static BASES: Kept<Folder, Option<String>> = RefCell::new(HashMap::new());
    static MODES: Kept<(ServerKey, String), Option<ThreadEnvMode>> = RefCell::new(HashMap::new());
}

/// The answer as far as it is known. It is asked for when `mark` differs from the last time.
fn known<K, T, F>(
    kept: &'static LocalKey<Kept<K, T>>,
    server: &ServerKey,
    key: &K,
    mark: &str,
    ask: impl FnOnce() -> F,
) -> Known<T>
where
    K: Clone + Eq + Hash + 'static,
    T: Clone + 'static,
    F: Future<Output = Result<T, String>> + 'static,
{
    let connected = world::connected(server);
    let (known, wanted) = kept.with(|kept| {
        let mut kept = kept.borrow_mut();
        let entry = kept.entry(key.clone()).or_insert_with(|| Entry {
            value: None,
            failed: false,
            loading: false,
            mark: None,
        });
        let wanted = connected && !entry.loading && entry.mark.as_deref() != Some(mark);
        if wanted {
            entry.loading = true;
            entry.mark = Some(mark.to_owned());
        }
        let known = Known {
            value: entry.value.clone(),
            loading: entry.value.is_none() && !entry.failed,
        };
        (known, wanted)
    });
    if wanted {
        let (key, answer) = (key.clone(), ask());
        drop(folders::to_the_end(async move {
            let answer = answer.await;
            kept.with(|kept| {
                if let Some(entry) = kept.borrow_mut().get_mut(&key) {
                    entry.loading = false;
                    entry.failed = answer.is_err();
                    if let Ok(value) = answer {
                        entry.value = Some(value);
                    }
                }
            });
            views::changed();
        }));
    }
    known
}

fn again<K: 'static, T: 'static>(
    kept: &'static LocalKey<Kept<K, T>>,
    which: impl Fn(&K, &Entry<T>) -> bool,
) {
    kept.with(|kept| {
        for (key, entry) in kept.borrow_mut().iter_mut() {
            if which(key, entry) {
                entry.mark = None;
            }
        }
    });
}

/// Asks once more for what could not be answered, after a connection came or went.
pub fn retry() {
    again(&TRACKED, |_, entry| entry.failed);
    again(&OWN, |_, entry| entry.failed);
    again(&BASES, |_, entry| entry.failed);
    again(&MODES, |_, entry| entry.failed);
}

/// The folders of a project, which are read again: a repository can be made at any time.
pub fn read_tracked_again(server: &ServerKey, project: &str) {
    again(&TRACKED, |key, _| key.0 == *server && key.1 == project);
    again(&MODES, |key, _| key.0 == *server && key.1 == project);
}

/// The same for every project on screen.
pub fn read_again() {
    again(&TRACKED, |_, _| true);
}

/// Invented answers count at once.
pub fn forget() {
    TRACKED.with(|kept| kept.borrow_mut().clear());
    OWN.with(|kept| kept.borrow_mut().clear());
    BASES.with(|kept| kept.borrow_mut().clear());
    MODES.with(|kept| kept.borrow_mut().clear());
}

/// Where the project's own file wants new chats to work.
pub fn mode_of_file(server: &ServerKey, id: &str) -> Option<ThreadEnvMode> {
    let key = (server.clone(), id.to_owned());
    let known = known(&MODES, server, &key, "", || {
        let (server, id) = key.clone();
        async move {
            Ok(match project_file::read(server, &id).await? {
                ProjectFile::Read(file) => file.default_thread_env_mode,
                ProjectFile::None | ProjectFile::Broken => None,
            })
        }
    });
    known.value.flatten()
}

pub fn tracked(server: &ServerKey, id: &str, project: &world::Project) -> Known<Vec<Tracked>> {
    let key = (server.clone(), id.to_owned());
    known(&TRACKED, server, &key, &project.tracked, || {
        let (server, id) = key.clone();
        async move {
            let project_id = ProjectId::new(id).map_err(|error| error.to_string())?;
            let input = WorkspaceListFoldersInput { project_id };
            let answer = ask::<methods::WorkspaceListFolders>(&server, input).await?;
            Ok(answer.folders.into_iter().map(wire::tracked).collect())
        }
    })
}

/// The folder a chat has of its own with a worktree of each repository, by where the chat works.
pub fn own_folder(folder: &Folder) -> Option<OwnFolder> {
    let known = known(&OWN, &folder.server, folder, "", || {
        let folder = folder.clone();
        async move {
            let input = WorkspaceTaskFolderInput {
                worktree_path: folder.path.clone(),
            };
            let answer = ask::<methods::WorkspaceTaskFolder>(&folder.server, input).await?;
            Ok(answer.task_folder.map(wire::own_folder))
        }
    });
    known.value.flatten()
}

pub fn set_own_folder(folder: &Folder, own: OwnFolder) {
    OWN.with(|kept| {
        if let Some(entry) = kept.borrow_mut().get_mut(folder) {
            entry.value = Some(Some(own));
        }
    });
}

/// What a new worktree starts from unless another branch is chosen: the default branch.
pub fn base(folder: &Folder) -> Option<String> {
    let (branch, is_default) = folders::with(folder, |state| {
        let local = state.status.as_ref().map(|status| &status.local);
        let default = local.is_some_and(|local| local.is_default);
        (state.branch().map(str::to_owned), default)
    });
    if is_default {
        return branch;
    }
    let mark = branch.unwrap_or_default();
    let known = known(&BASES, &folder.server, folder, &mark, || {
        let folder = folder.clone();
        async move {
            // The current and the default branch come first.
            let refs = list(&folder, None, 20, None).await?;
            Ok(branches::default_base(&refs).map(Into::into))
        }
    });
    known.value.flatten()
}

async fn list(
    folder: &Folder,
    query: Option<String>,
    limit: u64,
    kind: Option<vanish_client::contracts::VcsListRefsInputRefKind>,
) -> Result<Vec<Ref>, String> {
    let input = VcsListRefsInput {
        cwd: folder.path.clone(),
        query,
        cursor: None,
        include_matching_remote_refs: None,
        ref_kind: kind,
        refresh: None,
        limit: Some(limit),
    };
    let answer = ask::<methods::VcsListRefs>(&folder.server, input).await?;
    Ok(answer.refs.into_iter().map(wire::branch).collect())
}

/// One branch by its whole name.
pub async fn branch(folder: &Folder, name: &str) -> Result<Option<Ref>, String> {
    let refs = list(folder, Some(name.to_owned()), 10, None).await?;
    Ok(refs.into_iter().find(|item| item.name == name))
}

/// Whether a folder really has the branch checked out that a list says it has. None: it cannot
/// be read.
pub async fn checked_out(folder: &Folder, name: &str) -> Option<Vec<Ref>> {
    let kind = vanish_client::contracts::VcsListRefsInputRefKind::Local;
    list(folder, Some(name.to_owned()), 1, Some(kind))
        .await
        .ok()
}
