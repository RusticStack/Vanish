//! A local estimate for the picker. Bind the choice to all included untracked paths,
//! including names beyond the sample and new files in subagent worktrees.

use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};
use vanish_contracts::{OrchestrationV2AppThread, ThreadHandoffPreview};
use vanish_core::store::{moved::subagent_folders, reads};
use vanish_git::moves::Preview;

use super::depart::{Departures, Halt};
use super::history::MAX_SUBAGENTS;
use super::{What, scratch};

const MAX_PATHS: usize = 32;
const MAX_NAME_BYTES: usize = 8 * 1024;
const UNAVAILABLE: &str = "The checkout for this move is unavailable.";

impl Departures {
    pub(super) async fn preview(
        &self,
        thread: &OrchestrationV2AppThread,
        no_project: bool,
        instruction_revision: i64,
    ) -> Result<ThreadHandoffPreview, String> {
        let project_id = thread.project_id.clone();
        let store = &self.threads.env().store;
        let project = store
            .read(move |conn| reads::project(conn, &project_id))
            .await
            .map_err(|_| UNAVAILABLE)?
            .filter(|project| project.deleted_at.is_none())
            .ok_or(UNAVAILABLE)?;
        let cwd = thread
            .worktree_path
            .as_deref()
            .unwrap_or(&project.workspace_root);
        let mut files = if no_project {
            let folder = thread.worktree_path.clone().map(PathBuf::from);
            let root = PathBuf::from(&project.workspace_root);
            tokio::task::spawn_blocking(move || {
                scratch::list(&root, folder.as_deref()).map(|files| scratch_files(&files))
            })
            .await
            .map_err(|_| UNAVAILABLE)??
        } else {
            let id = thread.id.clone();
            let folders = store
                .read(move |conn| subagent_folders(conn, &id, MAX_SUBAGENTS))
                .await
                .map_err(|_| UNAVAILABLE)?;
            let extras: Vec<_> = folders
                .into_iter()
                .filter(|folder| folder != cwd)
                .map(PathBuf::from)
                .collect();
            self.git
                .preview(Path::new(cwd), &extras, &self.stop)
                .await
                .map_err(|error| error.to_string())?
        };
        let mut omissions = if no_project {
            vec!["Files ignored by .gitignore, node_modules, .env and .env.* stay here. The folder limit is 50 MiB or 10,000 entries.".to_owned()]
        } else {
            vec![
                format!("Git will leave {} ignored paths here. Tracked files still move. Use a separate worktree for parallel chats.", files.ignored),
                "Other repositories stay here. Git LFS files move as pointers. The destination may fetch commits and submodules.".to_owned(),
                "The Git bundle limit is 50 MiB. Subagent branches that do not fit stay here.".to_owned(),
            ]
        };
        omissions.push("Only recent messages move (up to 2,000 or 4 MiB). Older text and missing or excess attachments (200 MiB total) may be left behind.".to_owned());
        let revision = revision(cwd, &mut files.untracked, instruction_revision);
        let untracked_count = files.untracked.len() as u64;
        let mut bytes = 0;
        files.untracked.truncate(MAX_PATHS);
        files.untracked.retain_mut(|name| {
            *name = vanish_git::quote_git_path(name);
            bytes += name.len();
            bytes <= MAX_NAME_BYTES
        });
        Ok(ThreadHandoffPreview {
            estimated_bytes: files.estimated_bytes,
            untracked: files.untracked,
            untracked_count,
            omissions,
            revision,
        })
    }
}

pub(super) fn scratch_files(found: &[scratch::Found]) -> Preview {
    let mut files = Preview::default();
    for entry in found {
        if let What::File { path, .. } = &entry.what {
            files.estimated_bytes += entry.size;
            files.untracked.push(path.clone());
        }
    }
    files
}

fn revision(cwd: &str, paths: &mut [String], instruction_revision: i64) -> String {
    paths.sort_unstable();
    let mut digest = Sha256::new();
    digest.update(instruction_revision.to_le_bytes());
    digest.update(cwd.as_bytes());
    for name in paths {
        digest.update([0]);
        digest.update(name.as_bytes());
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn check(
    cwd: &str,
    paths: &mut [String],
    instruction_revision: i64,
    accepted: Option<&str>,
) -> Result<(), Halt> {
    if accepted.is_some_and(|expected| expected != revision(cwd, paths, instruction_revision)) {
        return Err(Halt::Blocked(
            "The files or instructions for this move changed. Review them and move again."
                .to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_paths_beyond_the_sample_require_review_even_after_reordering() {
        let mut paths: Vec<_> = (0..100).map(|i| format!("dir/file {i}")).collect();
        let accepted = revision("work", &mut paths, 1);
        paths.reverse();
        assert!(check("work", &mut paths, 1, Some(&accepted)).is_ok());
        assert!(check("work", &mut paths, 2, Some(&accepted)).is_err());
        assert!(check("other", &mut paths, 1, Some(&accepted)).is_err());
        paths.push("private.txt".to_owned());
        assert!(matches!(
            check("work", &mut paths, 1, Some(&accepted)),
            Err(Halt::Blocked(_))
        ));
    }
}
