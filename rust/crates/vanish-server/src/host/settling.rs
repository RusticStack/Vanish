//! What settling asks of the terminals.

use std::error::Error;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use vanish_contracts::ThreadId;
use vanish_core::model::{BoxFuture, SettingsSource as _};
use vanish_core::settling::{Host, ScriptRun, SettleScript};
use vanish_setup::{Observe, Outcome, Run, SetupScripts, Trigger, resolve_scripts};
use vanish_terminal::TerminalManager;

use super::records::Records;

pub(crate) struct SettleHost {
    pub(crate) records: Records,
    pub(crate) terminals: TerminalManager,
    pub(crate) scripts: SetupScripts,
    pub(crate) stop: CancellationToken,
}

impl SettleHost {
    async fn start(&self, script: SettleScript) -> Result<ScriptRun, Box<dyn Error + Send + Sync>> {
        let SettleScript {
            thread,
            worktree,
            may_write,
        } = script;
        let Some(project) = self.records.project(&thread.project_id).await? else {
            return Ok(ScriptRun::NotStarted);
        };
        let settings = self.records.settings.settings();
        let outcome = self
            .scripts
            .run_for_thread(Run {
                thread_id: thread.id.as_str(),
                link_origin: thread.link_origin.as_ref(),
                project_root: &project.workspace_root,
                scripts: resolve_scripts(&settings, &project.project_id, &project.scripts),
                worktree: &worktree,
                trigger: Trigger::Settle,
                may_write: Some(Arc::new(move || Box::pin(std::future::ready(may_write())))),
                observe: Some(Observe::default()),
            })
            .await?;
        let Outcome::Started(started) = outcome else {
            return Ok(ScriptRun::NotStarted);
        };
        let (written, completion, stop) = (
            started.command_written,
            started.completion,
            self.stop.clone(),
        );
        Ok(ScriptRun::Started {
            written: Box::pin(written.wait()),
            completed: Box::pin(async move {
                if let Some(completion) = completion {
                    let _ = completion.wait(&stop).await;
                }
            }),
        })
    }
}

impl Host for SettleHost {
    fn has_running_program<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        Box::pin(self.terminals.has_active_subprocess(thread_id.as_str()))
    }

    fn close_terminals<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, ()> {
        Box::pin(self.terminals.close_on_settle(thread_id.as_str()))
    }

    fn run_settle_script(
        &self,
        script: SettleScript,
    ) -> BoxFuture<'_, Result<ScriptRun, Box<dyn Error + Send + Sync>>> {
        Box::pin(self.start(script))
    }
}
