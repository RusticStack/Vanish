//! What starting a chat needs of the server: its folders, its worktree and the project's script.

use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use vanish_contracts::{ProjectId, ThreadId};
use vanish_core::dispatch::launch::{
    BranchNameRequest, LaunchHost, SetupExit, SetupScript, SetupScriptRequest,
};
use vanish_core::model::{BoxFuture, SettingsSource as _};
use vanish_git::GitDriver;
use vanish_github::clone::{ClonePhase, CloneTracker};
use vanish_providers::registry::Providers;
use vanish_setup::{Observe, Outcome, Run, SetupScripts, Trigger, resolve_scripts};
use vanish_terminal::TerminalManager;
use vanish_terminal::types::CloseInput;
use vanish_workspace::managed::ManagedFolders;
use vanish_workspace::taskfolders::TaskFolders;

use super::records::Records;
use super::texts::Texts;
use crate::rpc::blocking;

pub(crate) struct ChatStarts {
    pub(crate) resources: vanish_machine::HostResources,
    pub(crate) records: Records,
    pub(crate) driver: GitDriver,
    pub(crate) task_folders: Arc<TaskFolders>,
    pub(crate) clones: CloneTracker,
    pub(crate) managed: Arc<ManagedFolders>,
    pub(crate) texts: Arc<Texts>,
    pub(crate) setup_scripts: SetupScripts,
    pub(crate) terminals: TerminalManager,
    pub(crate) providers: Providers,
    pub(crate) stop: CancellationToken,
}

/// Why nothing can be started in a project whose repository is not there yet.
pub(crate) fn blocked_by_clone(clones: &CloneTracker, project: &ProjectId) -> Option<String> {
    let refusal = match clones.get(project.as_str())?.phase {
        ClonePhase::Done => return None,
        ClonePhase::Running => "The repository is still being cloned.",
        ClonePhase::Failed | ClonePhase::Cancelled => {
            "The repository was not cloned. Retry the clone first."
        }
    };
    Some(refusal.to_owned())
}

impl ChatStarts {
    async fn start(&self, request: SetupScriptRequest) -> Result<Option<SetupScript>, String> {
        let text = |error: vanish_core::model::Error| error.to_string();
        let thread = self.records.thread(&request.thread_id).await;
        if thread.map_err(text)?.is_none() {
            return Err("The chat no longer exists.".to_owned());
        }
        let project = self
            .records
            .project(&request.project_id)
            .await
            .map_err(text)?;
        let Some(project) = project else {
            return Ok(None);
        };
        let settings = self.records.settings.settings();
        let started = self
            .setup_scripts
            .run_for_thread(Run {
                thread_id: request.thread_id.as_str(),
                project_root: &request.project_root,
                scripts: resolve_scripts(&settings, &project.project_id, &project.scripts),
                worktree: &request.worktree_path,
                trigger: Trigger::Setup,
                may_write: Some(request.may_run),
                observe: request.on_output_line.map(|sink| Observe {
                    on_line: Some(sink),
                }),
            })
            .await
            .map_err(|error| error.to_string())?;
        let Outcome::Started(started) = started else {
            return Ok(None);
        };
        let stop = self.stop.clone();
        Ok(Some(SetupScript {
            name: started.script_name,
            command: started.script_command,
            terminal_id: started.terminal_id,
            cwd: started.cwd,
            runs_alongside_agent: started.is_async,
            completion: started.completion.map(|completion| {
                Box::pin(async move {
                    let ended = completion.wait(&stop).await;
                    let ended = ended.ok_or("The server stopped before the script ended.")?;
                    Ok(SetupExit {
                        skipped: ended.skipped,
                        exit_code: ended.exit_code.and_then(|code| i32::try_from(code).ok()),
                    })
                }) as BoxFuture<'static, Result<SetupExit, String>>
            }),
        }))
    }
}

impl LaunchHost for ChatStarts {
    fn reserve_checkout(&self) -> BoxFuture<'_, Option<tokio::sync::OwnedMutexGuard<()>>> {
        Box::pin(self.resources.reserve_checkout())
    }

    fn git(&self) -> GitDriver {
        self.driver.clone()
    }

    fn task_folders(&self) -> Arc<TaskFolders> {
        Arc::clone(&self.task_folders)
    }

    fn project_blocked(&self, project_id: &ProjectId) -> Option<String> {
        blocked_by_clone(&self.clones, project_id)
    }

    fn is_scratch_project<'a>(&'a self, project_id: &'a ProjectId) -> BoxFuture<'a, bool> {
        let (managed, project) = (Arc::clone(&self.managed), project_id.clone());
        Box::pin(blocking(move || managed.is_scratch_project(&project)))
    }

    fn folder_for_thread<'a>(
        &'a self,
        project_id: &'a ProjectId,
        thread_id: &'a ThreadId,
        text: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>> {
        let managed = Arc::clone(&self.managed);
        let (project, thread, text) = (project_id.clone(), thread_id.clone(), text.to_owned());
        Box::pin(blocking(move || {
            managed
                .folder_for_thread(&project, &thread, &text)
                .map_err(|error| error.to_string())
        }))
    }

    fn generate_branch_name(
        &self,
        request: BranchNameRequest,
    ) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move { self.texts.branch_name(&request).await })
    }

    fn start_setup_script(
        &self,
        request: SetupScriptRequest,
    ) -> BoxFuture<'_, Result<Option<SetupScript>, String>> {
        Box::pin(self.start(request))
    }

    fn close_terminal<'a>(
        &'a self,
        thread_id: &'a ThreadId,
        terminal_id: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(self.terminals.close(CloseInput {
            thread_id: thread_id.to_string(),
            terminal_id: Some(terminal_id.to_owned()),
            delete_history: true,
            expected_pid: None,
        }))
    }

    fn rescan_workspace<'a>(&'a self, cwd: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(self.providers.rescan_folder(cwd))
    }
}
