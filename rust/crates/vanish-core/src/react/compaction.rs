//! Idle compaction (`IdleCompactionService.ts`): sends `/compact` to an idle Claude thread shortly
//! before its prompt cache expires, or at once when its scheduled task fires again after that. It
//! costs a turn, so only the user's setting starts it, and not on an account that is at its limit.
//! The wait is in memory: a restart skips it.

use std::sync::Arc;

use serde_json::json;
use vanish_contracts::{
    ClaudeSettingsIdleCompaction as Own, DateTimeUtc, IdleCompactionMode as Mode,
    ProviderInstanceId, RunId, ScheduledTaskId, ServerSettings,
    ServerSettingsFullWireCompactIdleThreads as Older, ThreadId,
};

use super::{Reactors, Timer, Waiting};
use crate::decide::idle_compaction::{Window, window};
use crate::decide::view::View;
use crate::model::{BoxFuture, Error};
use crate::recovery::active_usage_limits;
use crate::threads::instance_enabled;

/// When a scheduled task writes into the same conversation of a thread again; `None` when it does
/// not.
pub type NextRun =
    Arc<dyn Fn(ScheduledTaskId, ThreadId) -> BoxFuture<'static, Option<DateTimeUtc>> + Send + Sync>;

struct Idle {
    account: ProviderInstanceId,
    window: Window,
    /// The scheduled task that sent the run.
    task: Option<ScheduledTaskId>,
    before_expiry: bool,
    capturing: bool,
}

impl Reactors {
    /// Without it, scheduled tasks do not make a thread compact.
    pub fn use_schedule(&self, next_run: NextRun) {
        let _ = self.next_run.set(next_run);
    }

    /// The run completed, or its compaction is due.
    pub(super) async fn compact_idle(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        waiting: &mut Waiting,
    ) -> Result<(), Error> {
        let now = self.env.clock.now();
        let settings = self.env.settings.settings();
        let (thread, run) = (thread_id.clone(), run_id.clone());
        let Some(idle) = self
            .view(move |view| read_idle(view, &settings, &thread, &run, now))
            .await?
        else {
            return Ok(());
        };
        let repeats = match (idle.task, self.next_run.get()) {
            (Some(task), Some(next_run)) => next_run(task, thread_id.clone()).await,
            _ => None,
        };
        let misses_cache = repeats.is_some_and(|next| next.epoch_millis() > idle.window.end_ms);
        if !misses_cache {
            if !idle.before_expiry {
                return Ok(());
            }
            if now.epoch_millis() < idle.window.start_ms
                && let Ok(start) = DateTimeUtc::from_epoch_millis(idle.window.start_ms)
            {
                let due = Timer::Compact(thread_id.clone(), run_id.clone());
                waiting.timers.insert((start, due));
                return Ok(());
            }
        }
        // The thread is busy until the capture commits, which reports the run again.
        if idle.capturing {
            return Ok(());
        }
        // The TypeScript server sent it all the same, straight into the limit.
        let limits = (self.env.store)
            .read(move |conn| active_usage_limits(conn, now))
            .await?;
        if (limits.iter()).any(|limit| limit.provider_instance_id == idle.account) {
            return Ok(());
        }
        // One compaction for each run, also when it is reported twice.
        self.client(json!({
            "type": "message.dispatch",
            "commandId": format!("server:idle-compact:{thread_id}:{run_id}"),
            "messageId": format!("idle-compact:{thread_id}:{run_id}"),
            "threadId": thread_id,
            "text": "/compact",
            "attachments": [],
            "createdBy": "agent",
            "creationSource": "server",
            "idleCompaction": "beforeCacheExpires",
            "dispatchMode": { "type": "start_immediately" },
        }))
        .await
    }
}

/// `None` when the thread is not to be compacted after this run.
fn read_idle(
    view: &View<'_>,
    settings: &ServerSettings,
    thread_id: &ThreadId,
    run_id: &RunId,
    now: DateTimeUtc,
) -> Result<Option<Idle>, Error> {
    let Some(thread) = view.thread(thread_id)? else {
        return Ok(None);
    };
    let instance_id = &thread.provider_instance_id;
    let driver = (settings.provider_instances.get(instance_id))
        .map_or(instance_id.as_str(), |instance| instance.driver.as_str());
    let mode = mode(settings, instance_id);
    if driver != "claudeAgent"
        || mode == Mode::Off
        || !instance_enabled(settings, Some(&thread.project_id), instance_id)
    {
        return Ok(None);
    }
    let Some(run) = view.run(thread_id, run_id)? else {
        return Ok(None);
    };
    let task = (view.message(&run.user_message_id)?).and_then(|message| message.scheduled_task_id);
    let before_expiry = mode == Mode::BeforeCacheExpires;
    if !before_expiry && task.is_none() {
        return Ok(None);
    }
    let Some(window) = window(view, &thread, now)?.filter(|window| window.run_id == *run_id) else {
        return Ok(None);
    };
    Ok(Some(Idle {
        account: instance_id.clone(),
        window,
        task,
        before_expiry,
        capturing: view.awaits_checkpoint_capture(&run)?,
    }))
}

/// The account's own choice, else the one for all (`resolveIdleCompaction`).
fn mode(settings: &ServerSettings, instance_id: &ProviderInstanceId) -> Mode {
    let own = settings
        .provider_instances
        .get(instance_id)
        .and_then(|instance| instance.config.as_ref()?.get("idleCompaction").cloned())
        .and_then(|own| serde_json::from_value(own).ok());
    match own {
        Some(Own::OnReturn) => Mode::OnReturn,
        Some(Own::BeforeCacheExpires) => Mode::BeforeCacheExpires,
        Some(Own::Off) => Mode::Off,
        Some(Own::Default) | None => {
            settings
                .idle_compaction
                .unwrap_or(match settings.compact_idle_threads {
                    Older::IdleCompactionMode(mode) => mode,
                    Older::Flag(true) => Mode::BeforeCacheExpires,
                    Older::Flag(false) => Mode::OnReturn,
                })
        }
    }
}
