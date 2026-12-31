//! What the core's effects and policies ask of the rest of the server.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use vanish_assets::Assets;
use vanish_contracts::{
    ModelSelection, OrchestrationV2AppThread, ProjectId, ProviderInstanceId, Redacted, RuntimeMode,
    ThreadId,
};
use vanish_core::decide::policy::PolicyHost;
use vanish_core::effects::{
    Hold, Host, PromptCommandResult, RepositoryFolder, TitleRequest, WorkspaceFailure,
};
use vanish_core::model::{BoxFuture, Error, ProjectRecord, SettingsSource as _};
use vanish_device::Devices;
use vanish_git::broadcaster::Broadcaster;
use vanish_git::status::StatusHost as _;
use vanish_preview::Preview;
use vanish_providers::registry::Providers;
use vanish_setup::{Observe, Outcome, SetupScripts, Trigger, resolve_scripts};
use vanish_terminal::TerminalManager;
use vanish_terminal::types::CloseInput;
use vanish_workflows::tasks::ScheduledTasks;
use vanish_workspace::git::Git as WorkspaceGit;
use vanish_workspace::lease::Leases;
use vanish_workspace::paths;
use vanish_workspace::restore::Restorer;
use vanish_workspace::taskfolders::TaskFolders;

use super::models;
use super::records::Records;
use super::source::GitHost;
use super::terminals::restore_thread;
use super::texts::Texts;
use super::thread_folders::{self, ThreadFolders};
use crate::rpc::blocking;

/// The code clients offer a repair for.
const WORKSPACE_MISSING: &str = "vanish_workspace_missing";

/// Checkouts being prepared by a turn that holds their lease already: a setup terminal opened
/// there must not wait for it.
#[derive(Clone, Default)]
pub(crate) struct Preparing(Arc<Mutex<HashSet<String>>>);

impl Preparing {
    fn begin(&self, worktree: &str) -> impl Drop + use<> {
        struct End(Preparing, String);
        impl Drop for End {
            fn drop(&mut self) {
                self.0.set().remove(&self.1);
            }
        }
        self.set().insert(worktree.to_owned());
        End(self.clone(), worktree.to_owned())
    }

    fn set(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn holds(&self, cwd: &str) -> bool {
        self.set()
            .iter()
            .any(|worktree| paths::is_within(worktree, cwd))
    }
}

pub(crate) struct CoreHost {
    pub(crate) moves: OnceLock<vanish_peers::Moves>,
    pub(crate) resources: vanish_machine::HostResources,
    pub(crate) records: Records,
    pub(crate) leases: Leases,
    pub(crate) restorer: Arc<Restorer>,
    pub(crate) task_folders: Arc<TaskFolders>,
    pub(crate) runner: Arc<dyn WorkspaceGit>,
    pub(crate) source: Arc<GitHost>,
    pub(crate) broadcaster: Broadcaster<GitHost>,
    pub(crate) texts: Arc<Texts>,
    pub(crate) assets: Assets,
    pub(crate) terminals: TerminalManager,
    pub(crate) preview: Preview,
    pub(crate) devices: Devices,
    pub(crate) scheduled: ScheduledTasks,
    pub(crate) preparing: Preparing,
    pub(crate) setup_scripts: SetupScripts,
    pub(crate) providers: Providers,
    pub(crate) stop: CancellationToken,
}

/// The folders of one thread, as the policy and the checkpoints need them.
#[derive(Clone)]
pub(crate) struct FolderReader {
    pub(crate) records: Records,
    pub(crate) task_folders: Arc<TaskFolders>,
    pub(crate) runner: Arc<dyn WorkspaceGit>,
}

impl FolderReader {
    fn read(
        &self,
        project: Option<&ProjectRecord>,
        worktree: Option<&str>,
    ) -> Result<ThreadFolders, String> {
        let task_folder = match worktree {
            Some(worktree) => self
                .task_folders
                .find(worktree)
                .map_err(|error| error.detail)?,
            None => None,
        };
        Ok(thread_folders::of_thread(
            &*self.runner,
            &self.records.home_text(),
            project,
            worktree,
            task_folder.as_ref(),
        ))
    }
}

type ModesOf = dyn Fn(&ProviderInstanceId) -> Vec<RuntimeMode> + Send + Sync;

/// Reads the folders again for every turn that starts.
pub(crate) struct Policy {
    pub(crate) folders: FolderReader,
    pub(crate) runtime: Handle,
    pub(crate) modes: Arc<ModesOf>,
}

impl PolicyHost for Policy {
    fn supported_runtime_modes(&self, instance: &ProviderInstanceId) -> Vec<RuntimeMode> {
        (self.modes)(instance)
    }

    /// The agent's processes get no variables: they use the user's own logins as they are.
    fn workspace(
        &self,
        project: Option<&ProjectId>,
        worktree_path: Option<&str>,
        _instance: &ProviderInstanceId,
        _cwd: &str,
    ) -> (Option<Value>, BTreeMap<String, Redacted<String>>) {
        let project = project
            .and_then(|id| self.runtime.block_on(self.folders.records.project(id)).ok())
            .flatten();
        let found = self
            .folders
            .read(project.as_ref(), worktree_path)
            .unwrap_or_else(|detail| {
                tracing::warn!(detail, "could not read the folders of a thread");
                ThreadFolders::default()
            });
        let workspace = (!found.folders.is_empty()).then(|| {
            let folders: Vec<Value> = found
                .folders
                .iter()
                .map(|folder| {
                    json!({
                        "name": folder.name,
                        "path": folder.path,
                        "isGitRepository": folder.is_git_repository,
                    })
                })
                .collect();
            json!({ "folders": folders, "extraRoots": found.extra_roots })
        });
        (workspace, BTreeMap::new())
    }
}

impl CoreHost {
    pub(crate) fn folders(&self) -> FolderReader {
        FolderReader {
            records: self.records.clone(),
            task_folders: Arc::clone(&self.task_folders),
            runner: Arc::clone(&self.runner),
        }
    }

    /// The repositories a turn in a project's own checkout may write to.
    async fn shared_roots(&self, project: &ProjectRecord) -> Vec<String> {
        let (reader, own) = (self.folders(), project.clone());
        let found = blocking(move || reader.read(Some(&own), None))
            .await
            .unwrap_or_default();
        let mut roots = Vec::new();
        let folders = found.folders.into_iter().map(|folder| folder.path);
        for folder in std::iter::once(project.workspace_root.clone()).chain(folders) {
            let root = self.source.root(&folder).await.unwrap_or(folder);
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        roots
    }
}

impl CoreHost {
    /// Runs the project's setup script in a checkout that was just put back, once for all threads
    /// that share it.
    async fn run_setup(
        &self,
        thread: &OrchestrationV2AppThread,
        worktree: &str,
    ) -> Result<(), String> {
        let Some(_running) = self.restorer.begin_setup(worktree, false) else {
            return Ok(());
        };
        let project = self.records.project(&thread.project_id).await;
        let Some(project) = project.map_err(|error| error.to_string())? else {
            return Ok(());
        };
        let settings = self.records.settings.settings();
        let started = self
            .setup_scripts
            .run_for_thread(vanish_setup::Run {
                thread_id: thread.id.as_str(),
                project_root: &project.workspace_root,
                scripts: resolve_scripts(&settings, &project.project_id, &project.scripts),
                worktree,
                trigger: Trigger::Setup,
                may_write: None,
                observe: Some(Observe::default()),
            })
            .await
            .map_err(|error| error.to_string())?;
        if let Outcome::Started(started) = started
            && !started.is_async
            && let Some(completion) = started.completion
        {
            let ended = completion.wait(&self.stop).await;
            let exit_code = ended.and_then(|ended| ended.exit_code);
            if exit_code != Some(0) {
                let code =
                    exit_code.map_or_else(|| "no exit code".to_owned(), |code| code.to_string());
                return Err(format!("Setup script exited with {code} in '{worktree}'."));
            }
        }
        self.restorer
            .setup_done(worktree)
            .map_err(|error| error.to_string())
    }
}

impl Host for CoreHost {
    fn wait_for_delegation(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.resources.wait_for_delegation())
    }

    fn background_busy(&self) -> BoxFuture<'_, bool> {
        Box::pin(self.resources.background_busy())
    }

    fn generate_title<'a>(
        &'a self,
        request: &'a TitleRequest,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(self.texts.title(request))
    }

    fn lease_turn_start<'a>(
        &'a self,
        cwd: &'a str,
        project: Option<&'a ProjectRecord>,
    ) -> BoxFuture<'a, Hold> {
        Box::pin(async move {
            let roots = match project {
                Some(project) => self.shared_roots(project).await,
                None => vec![cwd.to_owned()],
            };
            let (leases, cwd) = (self.leases.clone(), cwd.to_owned());
            blocking(move || {
                let reserved = leases.turn_start_reservation(&cwd);
                let roots: Vec<&str> = roots.iter().map(String::as_str).collect();
                Box::new((leases.turn_starts(&roots), reserved)) as Hold
            })
            .await
        })
    }

    fn is_managed_worktree(&self, worktree: &str) -> bool {
        self.restorer.is_managed_worktree(worktree)
    }

    fn takes_checkpoints(&self) -> bool {
        self.records.settings.settings().checkpoints_enabled
    }

    fn lease_rollback<'a>(
        &'a self,
        worktree: &'a str,
        restores_files: bool,
    ) -> BoxFuture<'a, Hold> {
        let (leases, worktree) = (self.leases.clone(), worktree.to_owned());
        Box::pin(blocking(move || {
            let restore = restores_files.then(|| leases.checkpoint_restore(&worktree));
            Box::new((leases.workspace(&worktree), restore)) as Hold
        }))
    }

    /// The caller holds the lease of the checkout.
    fn prepare_workspace<'a>(
        &'a self,
        thread: &'a OrchestrationV2AppThread,
        compaction: bool,
    ) -> BoxFuture<'a, Result<(), WorkspaceFailure>> {
        Box::pin(async move {
            let Some(worktree) = thread.worktree_path.clone() else {
                return Ok(());
            };
            let _preparing = self.preparing.begin(&worktree);
            let restorer = Arc::clone(&self.restorer);
            let restore = restore_thread(thread);
            let folder = worktree.clone();
            blocking(move || {
                if compaction && restorer.find_removed(&restore).is_some() {
                    return Err(WorkspaceFailure {
                        signal: "removed-worktree-compaction",
                        title: "Cannot compact without the thread's worktree".to_owned(),
                        message: "This thread's worktree was removed. Send a message to recreate \
                                  it before compacting."
                            .to_owned(),
                        code: None,
                    });
                }
                restorer.restore_leased(&restore).map_err(|error| {
                    let missing = Path::new(&worktree)
                        .try_exists()
                        .is_ok_and(|exists| !exists);
                    WorkspaceFailure {
                        signal: "worktree-recreate-failure",
                        title: "Couldn't recreate thread workspace".to_owned(),
                        message: if missing {
                            format!(
                                "This thread's workspace folder no longer exists or is not a \
                                 directory: {worktree}"
                            )
                        } else {
                            error.to_string()
                        },
                        code: missing.then(|| WORKSPACE_MISSING.to_owned()),
                    }
                })
            })
            .await?;
            self.run_setup(thread, &folder)
                .await
                .map_err(|message| WorkspaceFailure {
                    signal: "worktree-setup-failure",
                    title: "Couldn't set up restored workspace".to_owned(),
                    message,
                    code: None,
                })
        })
    }

    fn check_import<'a>(
        &'a self,
        thread_id: &'a ThreadId,
        destination: &'a vanish_contracts::OrchestrationV2ImportDestination,
        before_open: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let moves = self.moves.get().ok_or("The destination is not ready.")?;
            let id = &destination.target.instance_id;
            if before_open {
                models::refresh_import(&self.providers, id).await;
            } else {
                self.providers.refresh_account(id).await;
            }
            moves.check_destination(thread_id, destination).await
        })
    }

    fn offered_selection<'a>(
        &'a self,
        selection: &'a ModelSelection,
    ) -> BoxFuture<'a, Result<Option<ModelSelection>, String>> {
        Box::pin(models::offered(&self.providers, selection))
    }

    fn prompt_command<'a>(
        &'a self,
        instance_id: &'a ProviderInstanceId,
        text: &'a str,
        sent_by_person: bool,
    ) -> BoxFuture<'a, Option<PromptCommandResult>> {
        Box::pin(async move {
            if !self.providers.is_sign_out_command(instance_id, text, false) {
                return None;
            }
            if !sent_by_person {
                return Some(Err(
                    "Only a person can sign out of a provider from chat. Sign out in Settings."
                        .to_owned(),
                ));
            }
            let done = self.providers.sign_out(instance_id).await;
            Some(done.map(|_| ()).map_err(|error| error.detail))
        })
    }

    fn repository_folders<'a>(
        &'a self,
        thread: &'a OrchestrationV2AppThread,
    ) -> BoxFuture<'a, Option<Vec<RepositoryFolder>>> {
        Box::pin(async move {
            let project = self.records.project(&thread.project_id).await.ok()?;
            let (reader, worktree) = (self.folders(), thread.worktree_path.clone());
            blocking(move || {
                let worktree = worktree.as_deref();
                let mut folders = reader
                    .read(project.as_ref(), worktree)
                    .inspect_err(|detail| {
                        tracing::warn!(detail, "could not read the folders of a thread");
                    })
                    .ok()?
                    .folders;
                folders.retain(|folder| folder.is_git_repository);
                let below = thread_folders::submodules(project.as_ref(), worktree, &folders);
                folders.extend(below);
                Some(
                    folders
                        .into_iter()
                        .map(|folder| RepositoryFolder {
                            path: folder.path,
                            name: folder.name,
                            repository_path: folder.repository_path,
                        })
                        .collect(),
                )
            })
            .await
        })
    }

    fn workspace_changed<'a>(&'a self, cwds: Vec<String>) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            for cwd in &cwds {
                self.source.changed(Path::new(cwd)).await;
                self.source.invalidate_change_requests(Path::new(cwd));
            }
            // A project can hold dozens of repositories; the next turn does not wait for them.
            let broadcaster = self.broadcaster.clone();
            tokio::spawn(async move {
                for cwd in cwds {
                    if let Err(error) = broadcaster.files_changed(&cwd).await {
                        tracing::warn!(cwd, %error, "the status after a turn could not be read");
                    }
                }
            });
        })
    }

    fn cleanup_scheduled_tasks<'a>(
        &'a self,
        thread_id: &'a ThreadId,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let deleted = self.scheduled.delete_for_thread(thread_id).await;
            deleted.map_err(|error| Error::Projection {
                thread_id: thread_id.clone(),
                cause: Some(error.message),
            })
        })
    }

    fn cleanup_terminals<'a>(
        &'a self,
        thread_id: &'a ThreadId,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.terminals
                .close(CloseInput {
                    thread_id: thread_id.to_string(),
                    terminal_id: None,
                    delete_history: true,
                    expected_pid: None,
                })
                .await;
            Ok(())
        })
    }

    fn cleanup_previews<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>> {
        self.preview.close_thread(thread_id.as_str());
        self.devices.chat_ended(thread_id);
        Box::pin(std::future::ready(Ok(())))
    }

    fn cleanup_attachments<'a>(
        &'a self,
        attachment_ids: &'a [String],
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.assets
                .remove_attachments(attachment_ids.to_vec())
                .await
                .map_err(|error| Error::EffectOutbox {
                    operation: "remove attachments",
                    effect_id: None,
                    cause: error.to_string(),
                })
        })
    }
}
