//! `vanish_thread_launch`: a chat of its own, in the project's folder or a new worktree.

use std::path::Path;
use std::time::Duration;

use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    ChatAttachment, MessageId, ModelSelection, OrchestrationV2Actor as Actor,
    OrchestrationV2CreationSource as Source,
    OrchestrationV2ThreadLaunchWorkspaceStrategy as Strategy, OrchestrationV2ThreadShell as Shell,
    OrchestratorMcpFailureCode as Code, OrchestratorMcpInteractionMode, OrchestratorMcpRuntimeMode,
    ProjectId, ProviderOptionSelections, RunId, ServerProvider, ThreadId,
};
use vanish_core::decide::runs::output_request_problem;
use vanish_core::dispatch::launch::{InitialMessage, LaunchError, LaunchInput, Launched};
use vanish_core::model::ProjectRecord;
use vanish_core::store::reads;
use vanish_core::threads::{Threads, Wait, run_outcome};
use vanish_github::pull::PullRef;

use super::Answer;
use super::files::{attachment_id, is_pending};
use crate::caller::{Acting, Call, command};
use crate::error::Failure;
use crate::host::Fresh;
use crate::ids::{made, new_command};
use crate::modes::{
    asked_interaction, asked_runtime, refuse_agent_mode, resolve_interaction_mode,
    resolve_runtime_mode,
};
use crate::providers::{all_descriptors, check_options, require_advertised, selections};
use crate::text::first_line;
use crate::token::Asker;

/// How long a launch is followed for `notifyOnCompletion`.
const FOLLOWED: Duration = Duration::from_hours(24);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LaunchArguments {
    project_id: Option<ProjectId>,
    scratch: Option<bool>,
    review_pull_request: Option<String>,
    title: String,
    generate_title: Option<bool>,
    model_selection: Option<ModelSelection>,
    runtime_mode: Option<OrchestratorMcpRuntimeMode>,
    interaction_mode: Option<OrchestratorMcpInteractionMode>,
    workspace_strategy: Option<Value>,
    #[serde(default)]
    message: String,
    #[serde(default)]
    attachments: Vec<ChatAttachment>,
    output_schema: Option<IndexMap<String, Value>>,
    client_request_id: Option<String>,
    notify_on_completion: Option<bool>,
}

fn invalid(message: &str) -> Failure {
    Failure::invalid(message)
}

fn kind_of(strategy: Option<&Value>) -> Option<&str> {
    strategy?.get("type")?.as_str()
}

/// What the caller can do about a worktree that cannot be made.
fn hint(error: &LaunchError, branch: Option<&str>, from_origin: bool) -> String {
    match error.operation {
        "provision-worktree" => {
            "Pass `repositories` paths from the project's tracked Git folders.".to_owned()
        }
        "ThreadLaunchRepositoryUnusableError" => {
            "Fix the repository's Git configuration, or use workspaceStrategy: {type: \"root\"}."
                .to_owned()
        }
        "ThreadLaunchNotRepositoryError" => {
            "Use workspaceStrategy: {type: \"root\"}, or pass the projectId of a Git repository."
                .to_owned()
        }
        "ThreadLaunchBranchExistsError" => {
            "Pass a branch name that does not exist yet, or omit branch to get a generated name."
                .to_owned()
        }
        "ThreadLaunchBranchConflictError" => {
            let flat = branch
                .filter(|branch| branch.contains('/'))
                .map(|branch| format!(", such as \"{}\"", branch.replace('/', "-")));
            format!(
                "Use a name that does not nest under or contain an existing branch{}.",
                flat.unwrap_or_default()
            )
        }
        _ => format!(
            "Pass a branch, tag, or commit that exists there{}",
            if from_origin {
                "; no remote of the project has it either."
            } else {
                ", or set startFromOrigin:true if it exists only on a remote."
            }
        ),
    }
}

impl LaunchArguments {
    fn is_silent(&self) -> bool {
        self.message.trim().is_empty() && self.attachments.is_empty()
    }

    fn check(&self) -> Result<(), Failure> {
        if self.generate_title == Some(true) && self.is_silent() {
            return Err(invalid(
                "Title generation requires a message or attachments. No thread was created.",
            ));
        }
        if let Some(schema) = &self.output_schema {
            let problem = output_request_problem(schema, &self.message, &self.attachments);
            let problem = problem.or_else(|| {
                let missing = self.message.trim().is_empty();
                missing.then(|| "outputSchema needs a message that asks for the result.".to_owned())
            });
            if let Some(problem) = problem {
                return Err(Failure::invalid(problem));
            }
        }
        if !self.attachments.iter().all(is_pending) {
            return Err(invalid(
                "A new thread accepts only pending attachment uploads.",
            ));
        }
        if self.scratch == Some(true)
            && (self.project_id.is_some() || self.workspace_strategy.is_some())
        {
            return Err(invalid(
                "scratch:true picks its own project and folder; omit projectId and workspaceStrategy.",
            ));
        }
        Ok(())
    }
}

impl Call<'_> {
    /// Only a worktree of the project, so that a launch cannot reach any other folder. The path
    /// is the one Git knows, so the chat stays bound to that worktree.
    async fn project_worktree(&self, root: &str, wanted: &str) -> Result<String, Failure> {
        let git = self.git();
        let known = git
            .list_worktree_paths(Path::new(root), None, &CancellationToken::new())
            .await
            .unwrap_or_default();
        let wanted = wanted.to_owned();
        let found = super::blocking(move || {
            let wanted = std::fs::canonicalize(wanted).ok()?;
            known
                .into_iter()
                .find(|path| std::fs::canonicalize(path).is_ok_and(|path| path == wanted))
        })
        .await?;
        found
            .map(|path| path.to_string_lossy().into_owned())
            .ok_or_else(|| {
                invalid(
                    "worktreePath must be one of the project's git worktrees. vanish_worktree_list shows them.",
                )
            })
    }

    /// Where new work starts when the caller does not say: the remote's default branch, else the
    /// branch that is checked out.
    async fn default_base(&self, root: &str) -> Result<String, Failure> {
        if let Some((remote, Some(branch))) = self.remote_default(root).await {
            return Ok(format!("{remote}/{branch}"));
        }
        if self.commit(root, "HEAD").await.is_none() {
            return Ok("HEAD".to_owned());
        }
        let git = self.git();
        let branch = git
            .checked_out_branch(Path::new(root), &CancellationToken::new())
            .await
            .map_err(|_| {
                Failure::new(
                    Code::OrchestrationError,
                    "Could not read the project's current branch for the new worktree. No thread was created. Retry, or pass workspaceStrategy.",
                )
            })?;
        Ok(branch.unwrap_or_else(|| "HEAD".to_owned()))
    }

    async fn strategy(
        &self,
        asked: Option<Value>,
        project: Option<&ProjectRecord>,
        id: &ProjectId,
    ) -> Result<Strategy, Failure> {
        let Some(mut asked) = asked else {
            return made(serde_json::from_value(json!({ "type": "root" })));
        };
        let kind = kind_of(Some(&asked)).unwrap_or_default().to_owned();
        match (kind.as_str(), project) {
            ("existing_worktree", Some(project)) => {
                let wanted = asked.get("worktreePath").and_then(Value::as_str);
                let wanted = wanted.unwrap_or_default();
                let path = self
                    .project_worktree(&project.workspace_root, wanted)
                    .await?;
                asked["worktreePath"] = json!(path);
            }
            ("worktree", _) => {
                if asked.get("baseRef").is_none() {
                    let base = match project {
                        Some(project) => self.default_base(&project.workspace_root).await?,
                        None => "HEAD".to_owned(),
                    };
                    asked["baseRef"] = json!(base);
                }
                // Otherwise a stale local branch would silently be the base.
                if project.is_some() && asked.get("startFromOrigin").is_none() {
                    let from_origin = self.starts_from_origin(id);
                    asked["startFromOrigin"] =
                        json!(from_origin.map_err(|_| Failure::unavailable())?);
                }
            }
            _ => {}
        }
        serde_json::from_value(asked)
            .map_err(|error| Failure::invalid(format!("Invalid workspaceStrategy: {error}")))
    }

    fn check_model(
        caller: &Acting,
        providers: &[ServerProvider],
        asked: &ModelSelection,
    ) -> Result<ModelSelection, Failure> {
        let provider = providers
            .iter()
            .find(|provider| provider.instance_id == asked.instance_id);
        let held = caller
            .chat()
            .map(|chat| &chat.model_selection)
            .filter(|held| held.instance_id == asked.instance_id);
        refuse_agent_mode(
            caller.runtime_mode,
            selections(asked),
            &provider.map(all_descriptors).unwrap_or_default(),
            held.map(selections).unwrap_or_default(),
        )?;
        let mut selection = asked.clone();
        if let Some(provider) = provider {
            require_advertised(provider, &asked.model)?;
            let options = asked.options.as_ref().map(|_| selections(asked));
            selection.options =
                check_options(provider, &asked.model, options)?.map(ProviderOptionSelections);
        }
        Ok(selection)
    }

    /// The model the caller named, checked with the folder the chat runs in, whose own
    /// configuration can add models.
    async fn launch_model(
        &self,
        caller: &Acting,
        folder: Option<&str>,
        asked: &ModelSelection,
    ) -> Result<ModelSelection, Failure> {
        let host = &self.mcp.host;
        let providers = host.providers(folder, Fresh::Known).await;
        match Self::check_model(caller, &providers, asked) {
            Err(error) if error.code == Code::ModelUnavailable && folder.is_some() => {
                let again = std::slice::from_ref(&asked.instance_id);
                let providers = host.providers(folder, Fresh::Of(again)).await;
                Self::check_model(caller, &providers, asked)
            }
            checked => checked,
        }
    }

    async fn first_message(
        &self,
        id: &ThreadId,
        message_id: &MessageId,
        input: &mut LaunchArguments,
    ) -> Result<(Option<InitialMessage>, Vec<String>), Failure> {
        // A blank message is none: some models fill every field.
        if input.is_silent() {
            return Ok((None, Vec::new()));
        }
        let attachments = std::mem::take(&mut input.attachments);
        let claimed = self.mcp.assets.claim(id, attachments).await;
        let claimed =
            claimed.map_err(|error| Failure::new(Code::OrchestrationError, error.to_string()))?;
        let schema = input.output_schema.take();
        let message = InitialMessage {
            message_id: Some(message_id.clone()),
            scheduled_task_id: None,
            sender_thread_id: self.own_id().cloned(),
            linked_sender: self.visitor_thread(),
            text: std::mem::take(&mut input.message),
            attachments: claimed.attachments,
            context: None,
            output_schema: schema.map(|schema| schema.into_iter().collect()),
        };
        Ok((Some(message), claimed.paths))
    }

    /// Removes the copies of uploads that no stored message has.
    async fn release_unused(
        &self,
        message_id: MessageId,
        copied: Vec<ChatAttachment>,
        paths: Vec<String>,
    ) {
        if paths.is_empty() {
            return;
        }
        let stored = self
            .read(move |conn| reads::message(conn, &message_id))
            .await;
        // When this cannot be told, the files stay.
        let Ok(stored) = stored else { return };
        let used = stored.is_some_and(|stored| {
            stored.attachments.iter().any(|one| {
                let id = attachment_id(one);
                copied.iter().any(|copy| attachment_id(copy) == id)
            })
        });
        if !used {
            self.mcp.assets.release(paths).await;
        }
    }

    /// Shows the new thread in the timeline of the calling one, as `create_threads` does.
    async fn show_launched(&self, own: &Shell, done: &Launched) -> Result<(), Failure> {
        let owner = self.parent_run(own, "No turn of the caller works.").await?;
        let record = owner.record(&new_command()?, &done.thread_id, done.run_id.as_ref())?;
        self.mcp.threads.dispatch(record).await?;
        Ok(())
    }

    pub(super) async fn launch_thread(&self, mut input: LaunchArguments) -> Answer {
        let caller = self.acts().await?;
        let runtime_mode = asked_runtime(input.runtime_mode);
        // Refused before anything else is looked at.
        resolve_runtime_mode(caller.runtime_mode, runtime_mode, None)?;
        let interaction_mode = resolve_interaction_mode(
            caller.interaction_mode,
            asked_interaction(input.interaction_mode),
        )?;
        let review = match input.review_pull_request.take() {
            Some(url) => {
                let pull = PullRef::from_url(&url).ok_or_else(|| {
                    invalid("Pass a recognized pull request URL in reviewPullRequest.")
                })?;
                let mut review = json!(pull);
                review["url"] = json!(url);
                Some(made(serde_json::from_value(review))?)
            }
            None => None,
        };
        // A repeated call has the same ids and starts nothing.
        let key = input.client_request_id.as_deref();
        let command_id = match key {
            Some(_) => self.keys(key).launch()?,
            None => new_command()?,
        };
        let thread_id = made(ThreadId::new(command_id.as_str()))?;
        let message_id = made(MessageId::new(command_id.as_str()))?;
        input.check()?;
        if input.notify_on_completion == Some(true) && caller.chat().is_none() {
            return Err(invalid(if self.visitor_thread().is_some() {
                "notifyOnCompletion cannot wake a thread on another computer. Use delegate_task with target.environmentId, or leave it out and follow with vanish_thread_wait. No thread was created."
            } else {
                "notifyOnCompletion wakes the calling thread, and this MCP client is not running inside a Vanish thread. Leave it out and follow with vanish_thread_wait. No thread was created."
            })
            .into());
        }
        let project_id = if input.scratch == Some(true) {
            let made = self.mcp.workspaces.ensure_scratch().await;
            made.map_err(|error| Failure::new(Code::OrchestrationError, error.to_string()))?
                .project_id
        } else {
            self.project(&caller, input.project_id.as_ref())?
        };
        // It keeps the model it started with and skips what only a new launch needs, which the
        // project may no longer pass.
        let before = match key {
            Some(_) => self.shell(&thread_id).await?,
            None => None,
        };
        let again = before.is_some();
        if before.is_some_and(|before| before.project_id != project_id) {
            return Err(invalid("A launch retry must use the original project.").into());
        }
        let asked = input.workspace_strategy.take();
        let project = if again && kind_of(asked.as_ref()) != Some("existing_worktree") {
            None
        } else {
            let project = self.find_project(&project_id).await?;
            Some(project.ok_or_else(|| invalid("The project was not found."))?)
        };
        let strategy = self.strategy(asked, project.as_ref(), &project_id).await?;
        let launched = if again {
            self.shell(&thread_id).await?
        } else {
            None
        };
        let model_selection = match (&input.model_selection, launched) {
            (_, Some(launched)) => launched.model_selection,
            (Some(asked), None) => {
                let folder = match &strategy {
                    Strategy::ExistingWorktree(existing) => Some(existing.worktree_path.as_str()),
                    _ => project
                        .as_ref()
                        .map(|project| project.workspace_root.as_str()),
                };
                self.launch_model(&caller, folder, asked).await?
            }
            (None, None) => match (caller.chat(), &project) {
                (Some(chat), _) => Some(chat.model_selection.clone()),
                (None, Some(project)) => self.default_model(project),
                (None, None) => None,
            }
            .ok_or_else(|| {
                invalid(
                    "Pass modelSelection: the project has no default model. orchestrator_capabilities lists providers and models.",
                )
            })?,
        };
        // A program from outside has no mode to pass on either.
        let is_outside = matches!(self.caller.asker, Asker::Outside { .. });
        let inherited_mode = if is_outside && runtime_mode.is_none() {
            self.default_runtime_mode(&project_id)
        } else {
            caller.runtime_mode
        };
        let runtime_mode = if again {
            resolve_runtime_mode(inherited_mode, runtime_mode, None)?
        } else {
            self.check_worktree(&project_id, &strategy).await?;
            let providers = self.mcp.host.providers(None, Fresh::Known).await;
            let modes = providers
                .iter()
                .find(|provider| provider.instance_id == model_selection.instance_id)
                .and_then(|provider| provider.supported_runtime_modes.as_deref());
            resolve_runtime_mode(
                inherited_mode,
                runtime_mode,
                modes.map(|modes| (&model_selection.instance_id, modes)),
            )?
        };
        let (message, paths) = self
            .first_message(&thread_id, &message_id, &mut input)
            .await?;
        let copied = message
            .as_ref()
            .map(|message| message.attachments.clone())
            .unwrap_or_default();
        let generate_title = input.generate_title == Some(true);
        let launched_in = project_id.clone();
        let done = self
            .mcp
            .launches
            .launch(LaunchInput {
                command_id,
                thread_id: Some(thread_id.clone()),
                reuse_existing_thread: false,
                project_check_started_at: None,
                project_id,
                title: first_line(Some(&input.title))
                    .unwrap_or(&input.title)
                    .to_owned(),
                review_pull_request: review,
                generate_title,
                title_renamed: !generate_title,
                model_selection,
                runtime_mode,
                interaction_mode,
                // A worker gets its caller's tools as they are now.
                group: None,
                workspace_strategy: strategy,
                initial_message: message,
                created_by: Actor::Agent,
                creation_source: Source::Mcp,
                delegated_from: self.visitor_thread().filter(|_| self.delegates()),
                launched_from: self.reference().filter(|_| !self.delegates()),
                workflow_run: None,
            })
            .await;
        if done.as_ref().map_or(true, |done| done.resumed) {
            self.release_unused(message_id, copied, paths).await;
        }
        let done = done.map_err(|error| match error.operation {
            "ThreadManagementProviderInstanceDisabledError" => Failure::invalid(error.detail),
            _ => {
                tracing::warn!(thread = %thread_id, %error, "a chat could not be launched");
                Failure::unavailable()
            }
        })?;
        // A repeated call leaves the group to the user.
        if let Some(own) = caller.chat()
            && !again
            && !done.resumed
        {
            self.mcp.group_spawned(&own.id, &done.thread_id).await;
            // The timeline has only threads of its own project.
            if own.project_id == launched_in
                && let Err(error) = self.show_launched(own, &done).await
            {
                tracing::debug!(?error, "a launched thread is not in its caller's timeline");
            }
        }
        let id = done.thread_id;
        let thread = self.shell(&id).await?.ok_or_else(Failure::unavailable)?;
        let run = match done.run_id {
            Some(run) => self.read(move |conn| reads::run(conn, &run)).await?,
            None => None,
        };
        let link = self.link(&id, &thread.title);
        if let (Some(run), Some(own), Some(true)) =
            (&run, self.own_id(), input.notify_on_completion)
        {
            let notice = Notice {
                threads: self.mcp.threads.clone(),
                caller: own.clone(),
                launched: id.clone(),
                run: run.id.clone(),
                link: link.clone(),
            };
            tokio::spawn(notice.send_at_end());
        }
        Ok(json!({
            "threadId": id,
            "link": link,
            "projectId": thread.project_id,
            "modelSelection": thread.model_selection,
            "runId": run.as_ref().map(|run| &run.id),
            "status": run.as_ref().map(|run| run.status),
        }))
    }

    /// Tells of a base or a branch name that cannot be used now, not later in the new chat.
    async fn check_worktree(
        &self,
        project: &ProjectId,
        strategy: &Strategy,
    ) -> Result<(), Failure> {
        let Strategy::Worktree(worktree) = strategy else {
            return Ok(());
        };
        let launches = &self.mcp.launches;
        let checked = launches.check_worktree_base(project, strategy, None).await;
        checked.map_err(|error| {
            let branch = worktree.branch.as_deref();
            let from_origin = worktree.start_from_origin == Some(true);
            Failure::invalid(format!(
                "{} No thread was created. {}",
                error.detail,
                hint(&error, branch, from_origin)
            ))
        })
    }
}

/// `notifyOnCompletion`: one message to the caller when the launch's first turn and the work it
/// delegated end. Best effort: a restart drops it.
struct Notice {
    threads: Threads,
    caller: ThreadId,
    launched: ThreadId,
    run: RunId,
    link: String,
}

impl Notice {
    async fn send_at_end(self) {
        if let Err(error) = self.follow().await {
            tracing::warn!(thread = %self.launched, ?error, "the end of a launched chat is not told");
        }
    }

    async fn follow(&self) -> Result<(), Failure> {
        let mut wait = Wait::for_run(self.launched.clone(), Some(self.run.clone()), FOLLOWED);
        wait.until_delegated_work_settled = true;
        let waited = self.threads.wait(wait).await?;
        let Some(run) = waited
            .result_run
            .or(waited.run)
            .filter(|_| !waited.timed_out)
        else {
            return Ok(());
        };
        let status = run_outcome(&run);
        let caller = self.caller.clone();
        let store = &self.threads.env().store;
        let caller = store
            .read(move |conn| vanish_core::read::thread_shell(conn, &caller))
            .await?;
        // An archived chat is not woken.
        if caller.is_none_or(|caller| caller.archived_at.is_some()) {
            return Ok(());
        }
        let (launched, status) = (&self.launched, status.as_str());
        let key = format!("here:{launched}:{}", self.run);
        let outcome = match status {
            "completed" | "failed" => status,
            "cancelled" | "interrupted" => "cancelled",
            _ => "unknown",
        };
        // The same ids for a repeated launch, whose notice is then the same one.
        let message = command(json!({
            "type": "message.dispatch",
            "commandId": format!("server:launch-notice:{key}"),
            "threadId": self.caller,
            "messageId": format!("message:launch-notice:{key}"),
            "text": format!(
                "The thread you launched, {}, ended: {status}. Read it with vanish_thread_read threadId {launched}.",
                self.link
            ),
            "notification": {
                "source": { "kind": "system", "launchedThreadId": launched },
                "threads": [{ "threadId": launched }],
                "outcome": outcome,
                "summary": format!("Launched thread {status}"),
            },
            "attachments": [],
            "dispatchMode": { "type": "queue_after_active" },
            "createdBy": "agent",
            "creationSource": "server",
        }))?;
        self.threads
            .dispatch(message)
            .await
            .map_err(|error| Failure::internal(&error))?;
        Ok(())
    }
}
