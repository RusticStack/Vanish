//! The records and commands behind task folders.

use std::path::Path;
use std::time::Duration;

use tokio::runtime::Handle;
use vanish_contracts::{ProjectId, TaskFolder, ThreadId, WorktreeLayoutCommandKind as Kind};
use vanish_core::model::{Error, SettingsSource as _};
use vanish_db::Schema;
use vanish_db::rusqlite::{self, OptionalExtension as _, params_from_iter};
use vanish_settings::ownership::iso_now;
use vanish_terminal::process::{OutputMode, RunInput, run};
use vanish_workspace::taskfolders::{Project, TaskHost, Thread, command_hash};
use vanish_workspace::types::Cancel;

use super::records::{Records, project_settings};

pub(crate) const SCHEMA: Schema = Schema {
    owner: "server",
    steps: &["
CREATE TABLE task_folders (
  root TEXT PRIMARY KEY,
  real_root TEXT NOT NULL,
  body TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX task_folders_real_root ON task_folders (real_root);
CREATE TABLE layout_command_approvals (
  project_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  command_hash TEXT NOT NULL,
  approved_at TEXT NOT NULL,
  PRIMARY KEY (project_id, kind)
) WITHOUT ROWID;
"],
};

const LAYOUT_COMMAND_TIMEOUT: Duration = Duration::from_secs(600);

pub(crate) struct TaskRecords {
    pub(crate) records: Records,
    pub(crate) runtime: Handle,
}

fn project(record: vanish_core::model::ProjectRecord) -> Project {
    Project {
        id: record.project_id,
        title: record.title,
        workspace_root: record.workspace_root,
        tracked_folders: record.tracked_folders,
    }
}

fn unreadable(error: serde_json::Error) -> Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(error)).into()
}

/// Every task folder on record.
pub(crate) async fn all(records: &Records) -> Result<Vec<TaskFolder>, Error> {
    records
        .store
        .read(|conn| {
            let mut statement =
                conn.prepare_cached("SELECT body FROM task_folders ORDER BY root")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.map(|body| serde_json::from_str(&body?).map_err(unreadable))
                .collect()
        })
        .await
}

/// Records what a person approved, or forgets it.
pub(crate) async fn approve(
    records: &Records,
    project: ProjectId,
    approvals: Vec<(Kind, Option<String>)>,
) -> Result<(), Error> {
    records
        .store
        .transact(move |tx| {
            for (kind, command) in &approvals {
                let Some(command) = command else {
                    tx.conn().execute(
                        "DELETE FROM layout_command_approvals WHERE project_id = ? AND kind = ?",
                        (project.as_str(), kind.as_str()),
                    )?;
                    continue;
                };
                tx.conn().execute(
                    "INSERT INTO layout_command_approvals
                       (project_id, kind, command_hash, approved_at) VALUES (?, ?, ?, ?)
                     ON CONFLICT (project_id, kind) DO UPDATE SET
                       command_hash = excluded.command_hash, approved_at = excluded.approved_at",
                    (
                        project.as_str(),
                        kind.as_str(),
                        command_hash(command),
                        iso_now(),
                    ),
                )?;
            }
            Ok(())
        })
        .await
}

impl TaskRecords {
    fn wait<T>(&self, work: impl Future<Output = Result<T, Error>>) -> Result<T, String> {
        self.runtime
            .block_on(work)
            .map_err(|error| error.to_string())
    }
}

impl TaskHost for TaskRecords {
    fn project(&self, id: &ProjectId) -> Result<Option<Project>, String> {
        Ok(self.wait(self.records.project(id))?.map(project))
    }

    fn projects(&self) -> Result<Vec<Project>, String> {
        let projects = self.wait(self.records.projects())?;
        Ok(projects.into_iter().map(project).collect())
    }

    fn thread(&self, id: &ThreadId) -> Result<Option<Thread>, String> {
        let thread = self.wait(self.records.thread(id))?;
        Ok(thread.map(|thread| Thread {
            project_id: thread.project_id,
            worktree_path: thread.worktree_path,
            branch: thread.branch,
        }))
    }

    fn thread_worktrees(&self) -> Result<Vec<(ThreadId, String)>, String> {
        let worktrees = self.wait(self.records.thread_worktrees())?;
        Ok(worktrees
            .into_iter()
            .map(|(id, worktree)| (id, worktree.path))
            .collect())
    }

    fn find_task_folder(&self, candidates: &[String]) -> Result<Option<TaskFolder>, String> {
        let candidates = candidates.to_vec();
        self.wait(self.records.store.read(move |conn| {
            let marks = vec!["?"; candidates.len()].join(",");
            let body: Option<String> = conn
                .query_row(
                    &format!(
                        "SELECT body FROM task_folders
                         WHERE root IN ({marks}) OR real_root IN ({marks})
                         ORDER BY length(root) DESC LIMIT 1"
                    ),
                    params_from_iter(candidates.iter().chain(&candidates)),
                    |row| row.get(0),
                )
                .optional()?;
            body.map(|body| serde_json::from_str(&body).map_err(unreadable))
                .transpose()
        }))
    }

    fn put_task_folder(&self, folder: &TaskFolder, real_root: &str) -> Result<(), String> {
        let mut folder = folder.clone();
        let real_root = real_root.to_owned();
        self.wait(self.records.store.transact(move |tx| {
            let stored: Option<String> = tx
                .conn()
                .query_row(
                    "SELECT body FROM task_folders WHERE root = ?",
                    [&folder.root],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(stored) = stored {
                let stored: TaskFolder = serde_json::from_str(&stored).map_err(unreadable)?;
                folder.project_id = stored.project_id;
                folder.project_root = stored.project_root;
                folder.anchor = stored.anchor;
            }
            let body = serde_json::to_string(&folder).map_err(unreadable)?;
            tx.conn().execute(
                "INSERT OR REPLACE INTO task_folders (root, real_root, body) VALUES (?, ?, ?)",
                (&folder.root, &real_root, &body),
            )?;
            Ok(())
        }))
    }

    fn remove_task_folder(&self, root: &str) -> Result<(), String> {
        let root = root.to_owned();
        self.wait(self.records.store.transact(move |tx| {
            tx.conn()
                .execute("DELETE FROM task_folders WHERE root = ?", [&root])?;
            Ok(())
        }))
    }

    fn worktrees_directory(&self) -> Option<String> {
        let settings = self.records.settings.settings();
        self.records
            .worktrees_directory(&settings.worktrees_directory)
    }

    fn managed_worktree_directories(&self) -> Vec<String> {
        self.records.managed_worktree_directories()
    }

    fn start_from_origin(&self, project: &ProjectId) -> Result<bool, String> {
        let settings = self.records.settings.settings();
        Ok(project_settings(&settings, project)
            .and_then(|project| project.new_worktrees_start_from_origin)
            .unwrap_or(settings.new_worktrees_start_from_origin))
    }

    fn approved_command_hash(
        &self,
        project: &ProjectId,
        kind: Kind,
    ) -> Result<Option<String>, String> {
        let project = project.clone();
        self.wait(self.records.store.read(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT command_hash FROM layout_command_approvals
                     WHERE project_id = ? AND kind = ?",
                    (project.as_str(), kind.as_str()),
                    |row| row.get(0),
                )
                .optional()?)
        }))
    }

    fn layout_commands_denied(&self) -> Option<String> {
        None
    }

    fn full_access_denied(&self) -> Option<String> {
        None
    }

    fn run_layout_command(
        &self,
        folder: &str,
        command: &str,
        env: &[(&'static str, String)],
        cancel: &Cancel,
    ) -> Result<(), String> {
        let shell = if cfg!(windows) {
            let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_owned());
            format!("{system}\\System32\\cmd.exe")
        } else {
            "sh".to_owned()
        };
        // A `GIT_DIR` the server inherited would point the command at another repository.
        let mut variables: Vec<(String, Option<String>)> = GIT_LOCATION
            .iter()
            .map(|name| ((*name).to_owned(), None))
            .collect();
        variables.extend(
            env.iter()
                .map(|(name, value)| ((*name).to_owned(), Some(value.clone()))),
        );
        let running = run(RunInput {
            command: shell,
            args: vec![command.to_owned()],
            shell: true,
            cwd: Some(Path::new(folder).to_owned()),
            timeout: LAYOUT_COMMAND_TIMEOUT,
            env: variables,
            max_output_bytes: 1_000_000,
            output_mode: OutputMode::Truncate,
            ..RunInput::default()
        });
        let output = self.runtime.block_on(async {
            tokio::pin!(running);
            loop {
                tokio::select! {
                    biased;
                    output = &mut running => break Some(output),
                    // The flag cannot wake anybody, so it is looked at while the command runs.
                    () = tokio::time::sleep(Duration::from_millis(100)) => {
                        if cancel.is_cancelled() {
                            break None;
                        }
                    }
                }
            }
        });
        match output {
            None => Err("The request was cancelled.".to_owned()),
            Some(Err(error)) => Err(error.to_string()),
            Some(Ok(output)) if output.code == Some(0) => Ok(()),
            // What it printed can hold secrets, so it stays out of the error.
            Some(Ok(output)) => Err(output.code.map_or_else(
                || "The command was ended.".to_owned(),
                |code| format!("The command exited with code {code}."),
            )),
        }
    }
}

const GIT_LOCATION: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
];
