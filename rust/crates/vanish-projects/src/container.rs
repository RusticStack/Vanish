//! Whether a folder only holds a repository's metadata and worktrees (`worktreeContainer.ts`).

use tokio_util::sync::CancellationToken;
use vanish_git::checkpoint::parse_gitfile_target;
use vanish_git::{Git, GitCommand};
use vanish_workspace::paths;

fn is_inside(parent: &str, child: &str) -> bool {
    paths::is_within_real(parent, child) && !paths::is_within_real(child, parent)
}

/// Its `.git` file points at metadata inside it, a linked worktree lives inside it, and the
/// repository is bare or has commits but no index. A checkout whose tracked files are all deleted
/// keeps its index, and a fresh one has no commit. What cannot be established answers false.
pub(crate) async fn is_worktree_container(git: &Git, root: &str) -> bool {
    let folder = root.to_owned();
    // A `.git` directory is an ordinary checkout, so only a `.git` file costs a Git process.
    let metadata = tokio::task::spawn_blocking(move || {
        let contents = std::fs::read_to_string(paths::join(&folder, ".git")).ok()?;
        let target = parse_gitfile_target(&contents)?;
        let git_dir = paths::real_path(&paths::resolve(&folder, target)).ok()?;
        let root = paths::real_path(&folder).ok()?;
        let has_index = std::fs::exists(paths::join(&git_dir, "index")).unwrap_or(true);
        is_inside(&root, &git_dir).then_some((root, has_index))
    });
    let Ok(Some((real_root, has_index))) = metadata.await else {
        return false;
    };
    let run = async |args: &[&str]| {
        let command = GitCommand::new("ProjectService.isWorktreeContainer", root)
            .args(args)
            .allow_failure();
        let output = git.run(command, &CancellationToken::new()).await.ok()?;
        (output.exit_code == 0).then_some(output.stdout)
    };
    let Some(bare) = run(&["rev-parse", "--is-bare-repository"]).await else {
        return false;
    };
    if bare.trim() != "true" {
        let commit = run(&["rev-parse", "--quiet", "--verify", "HEAD^{commit}"]).await;
        if commit.is_none() || has_index {
            return false;
        }
    }
    let listed = match run(&["worktree", "list", "--porcelain", "-z"]).await {
        Some(listed) => Some(listed),
        // Git before 2.36 refuses `-z` here.
        None => run(&["worktree", "list", "--porcelain"])
            .await
            .map(|listed| listed.replace('\n', "\0")),
    };
    let Some(listed) = listed else {
        return false;
    };
    let linked = tokio::task::spawn_blocking(move || {
        listed
            .split('\0')
            .filter_map(|field| field.strip_prefix("worktree "))
            // The first is the main worktree, here the metadata folder itself.
            .skip(1)
            .filter_map(|path| paths::real_path(path).ok())
            .any(|path| is_inside(&real_root, &path))
    });
    linked.await.unwrap_or(false)
}
