//! What each tool does. One arm per tool of `tools.json`; a test keeps the two together.

mod browser;
mod device;
mod environment;
mod files;
mod launch;
mod pages;
mod projects;
mod pulls;
mod read;
mod remote;
mod search;
mod secrets;
mod tasks;
mod threads;
mod work;
mod worktree;

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;
use vanish_contracts::ThreadId;
use vanish_git::GitDriver;

use crate::caller::Call;
use crate::error::{Failure, ToolError};
pub(crate) use browser::browser_for;
pub(crate) use device::devices_for;
pub(crate) use pulls::Watches;
pub(crate) use remote::target;

/// What an agent does when the user asks other models for a review: a skill that ships with Vanish.
const REVIEW: &str = include_str!("../../../../../skills/vanish-review/SKILL.md");

/// Which chat prepared an upload that is not sent yet. Only that chat may discard it.
#[derive(Default)]
pub(crate) struct Uploads {
    held: Mutex<VecDeque<(String, String)>>,
    /// One message with a request key at a time.
    sending: tokio::sync::Mutex<()>,
}

impl Uploads {
    /// Uploads end by themselves after a while, so the oldest are forgotten.
    const KEPT: usize = 256;

    fn add(&self, id: String, owner: String) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.len() == Self::KEPT {
            held.pop_front();
        }
        held.push_back((id, owner));
    }

    fn take(&self, id: &str, owner: &str) -> bool {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let at = held.iter().position(|(of, by)| of == id && by == owner);
        at.and_then(|at| held.remove(at)).is_some()
    }
}

/// The chats that move to a worktree now.
#[derive(Default)]
pub(crate) struct Handoffs(Mutex<HashSet<ThreadId>>);

pub(crate) struct Moving<'a>(&'a Handoffs, ThreadId);

impl Handoffs {
    /// `None` while another call moves the same chat.
    fn start(&self, thread: &ThreadId) -> Option<Moving<'_>> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(thread.clone())
            .then(|| Moving(self, thread.clone()))
    }
}

impl Drop for Moving<'_> {
    fn drop(&mut self) {
        let mut held = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.remove(&self.1);
    }
}

/// Tells `null`, which counts as given, from a field that is absent.
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Option<T>, D::Error> {
    T::deserialize(from).map(Some)
}

fn required<T>(value: Option<T>, name: &str) -> Result<T, Failure> {
    value.ok_or_else(|| Failure::invalid(format!("This action needs `{name}`.")))
}

/// Work that blocks, off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Failure> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|error| Failure::internal(&error))
}

type Answer = Result<Value, ToolError>;

fn answer(result: impl Serialize) -> Result<Value, ToolError> {
    serde_json::to_value(result).map_err(|error| Failure::internal(&error).into())
}

impl Call<'_> {
    fn git(&self) -> GitDriver {
        self.mcp.host.worktrees().git()
    }

    /// The commit `revision` names in the repository at `folder`.
    async fn commit(&self, folder: &str, revision: &str) -> Option<String> {
        let cancel = CancellationToken::new();
        let git = self.git();
        let found = git
            .resolve_commit(Path::new(folder), revision, &cancel)
            .await;
        found.ok()
    }

    /// The remote new work is measured against, and the branch it names as its default one.
    async fn remote_default(&self, folder: &str) -> Option<(String, Option<String>)> {
        let (git, cancel, folder) = (self.git(), CancellationToken::new(), Path::new(folder));
        let remote = git
            .resolve_primary_remote_name(folder, &cancel)
            .await
            .ok()?;
        let default = git
            .resolve_default_branch_name(folder, &remote, &cancel)
            .await;
        Some((remote, default.ok().flatten()))
    }

    pub(crate) async fn run(&self, input: Map<String, Value>) -> Result<Value, ToolError> {
        match self.tool.name.as_str() {
            "orchestrator_capabilities" => answer(self.capabilities(self.input(input)?).await?),
            "delegate_task" => answer(self.delegate_task(self.input(input)?).await?),
            "task_status" => answer(self.task_status(self.input(input)?).await?),
            "task_cancel" => answer(self.cancel_task(self.input(input)?).await?),
            "vanish_review" => {
                self.reads().await?;
                Ok(json!({ "how": REVIEW }))
            }
            "create_threads" => answer(self.create_threads(self.input(input)?).await?),
            "vanish_workflow_stop" => self.stop_workflow(self.input(input)?).await,
            "vanish_background_wait" => self.background_wait(self.input(input)?).await,
            "vanish_submit_output" => self.submit_output(self.input(input)?).await,
            "html_render" => self.render_page(self.input(input)?).await,
            "send_to_user" => self.send_to_user(self.input(input)?).await,
            "vanish_thread_launch" => self.launch_thread(self.input(input)?).await,
            "vanish_thread_list" => answer(self.list_threads(self.input(input)?).await?),
            "vanish_thread_search" => self.search_threads(self.input(input)?).await,
            "vanish_thread_read" => answer(self.read_thread(self.input(input)?).await?),
            "vanish_thread_update" => answer(self.update_thread(self.input(input)?).await?),
            "vanish_thread_send" => answer(self.send_message(self.input(input)?).await?),
            "vanish_thread_wait" => answer(self.wait_for_thread(self.input(input)?).await?),
            "vanish_thread_interrupt" => answer(self.interrupt_thread(self.input(input)?).await?),
            "vanish_thread_organize" => self.organize_thread(self.input(input)?).await,
            "vanish_thread_group" => self.group_thread(self.input(input)?).await,
            "vanish_thread_configure" => self.configure_thread(self.input(input)?).await,
            "vanish_thread_transfer" => self.transfer_thread(self.input(input)?).await,
            "vanish_thread_handoff" => self.propose_move(self.input(input)?).await,
            "vanish_environment_links" => self.list_computers().await,
            "vanish_pending_request" => self.pending_request(self.input(input)?).await,
            "vanish_queue" => self.queue(self.input(input)?).await,
            "request_secret" => self.request_secret(self.input(input)?).await,
            "schedule_task" => answer(self.save_task(self.input(input)?).await?),
            "list_scheduled_tasks" => self.list_tasks(self.input(input)?).await,
            "delete_scheduled_task" => self.delete_task(self.input(input)?).await,
            "run_scheduled_task_now" => self.run_task(self.input(input)?).await,
            "vanish_workflow" => self.workflow(self.input(input)?).await,
            "vanish_project_list" => self.list_projects(self.input(input)?).await,
            "vanish_project_read" => self.read_project(self.input(input)?).await,
            "vanish_project_create" => self.create_project(self.input(input)?).await,
            "vanish_project_update" => self.update_project(input).await,
            "vanish_project_delete" => self.delete_project(self.input(input)?).await,
            "vanish_project_clone" => self.clone_project(self.input(input)?).await,
            "vanish_attachment_prepare_upload" => self.prepare_upload(self.input(input)?).await,
            "vanish_attachment_discard" => self.discard_upload(self.input(input)?).await,
            "vanish_thread_send_attachments" => self.send_attachments(self.input(input)?).await,
            "vanish_environment_read" => self.read_environment().await,
            "vanish_environment_preferences_update" => {
                self.update_preferences(self.input(input)?).await
            }
            "vanish_mcp_servers_read" => self.read_servers(self.input(input)?).await,
            "vanish_mcp_server_update" => self.update_server(self.input(input)?).await,
            "vanish_worktree_list" => self.list_worktrees(self.input(input)?).await,
            "vanish_worktree_status" => self.worktree_status().await,
            "vanish_worktree_handoff" => self.move_to_worktree(self.input(input)?).await,
            "link_pull_request" => self.link_pull(self.input(input)?).await,
            "link_pull_requests" => self.link_pulls(self.input(input)?).await,
            "unlink_pull_request" => self.unlink_pull(self.input(input)?).await,
            "unlink_pull_requests" => self.unlink_pulls(self.input(input)?).await,
            "list_thread_pull_requests" => self.list_pulls(self.input(input)?).await,
            "watch_pull_request" => self.watch_pull(self.input(input)?, true).await,
            "unwatch_pull_request" => self.watch_pull(self.input(input)?, false).await,
            name => Err(ToolError::Arguments(format!("Tool '{name}' not found"))),
        }
    }
}
