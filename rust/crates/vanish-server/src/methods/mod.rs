//! The method table: which method exists and what answers it.

mod assets;
mod automation;
mod commands;
mod config;
mod device;
mod discovery;
mod files;
mod folders;
mod git;
mod launch;
pub(crate) mod machine;
mod mcp;
mod moves;
mod orca;
mod orchestration;
mod peers;
mod preview;
mod projects;
pub(crate) mod providers;
mod quit;
mod secrets;
mod service;
mod setup;
mod source_control;
mod storage;
mod terminals;
mod tools;
mod usage;

use std::pin::Pin;
use std::sync::Arc;

use vanish_contracts::{Method, methods as m};
use vanish_rpc::{Exit, Request, Sink};

use crate::rpc::{Connection, not_available, stream, unary};

type Answer = Pin<Box<dyn Future<Output = Exit> + Send>>;

pub(crate) fn call(
    connection: Arc<Connection>,
    method: Method,
    request: Request,
    sink: Sink,
) -> Answer {
    let server = Arc::clone(&connection.server);
    // Each answer is boxed on its own, so that a small request does not carry the largest one's
    // state around.
    macro_rules! one {
        ($method:ident, $work:expr) => {
            Box::pin(unary::<m::$method, _, _, _, _>(request, move |input| {
                $work(server, input)
            }))
        };
    }
    macro_rules! many {
        ($method:ident, $work:expr) => {
            Box::pin(stream::<m::$method, _, _, _>(
                request,
                sink,
                move |input, out| $work(server, input, out),
            ))
        };
    }
    // For methods that tell one window from another.
    macro_rules! own {
        ($method:ident, $work:expr) => {
            Box::pin(unary::<m::$method, _, _, _, _>(request, move |input| {
                $work(connection, input)
            }))
        };
    }
    match method {
        Method::ServerProbe => one!(ServerProbe, config::probe),
        Method::ToolsList => one!(ToolsList, tools::list),
        Method::ServerGetConfig => one!(ServerGetConfig, config::get),
        Method::SubscribeServerConfig => many!(SubscribeServerConfig, config::subscribe),
        Method::SubscribeServerLifecycle => many!(SubscribeServerLifecycle, config::lifecycle),
        Method::ServerGetSettings => one!(ServerGetSettings, config::settings),
        Method::ServerUpdateSettings => one!(ServerUpdateSettings, config::update_settings),
        Method::ServerUpsertKeybinding => one!(ServerUpsertKeybinding, config::upsert_keybinding),
        Method::ServerRemoveKeybinding => one!(ServerRemoveKeybinding, config::remove_keybinding),
        Method::ProjectsListEntries => one!(ProjectsListEntries, files::list),
        Method::ProjectsListIgnoredFiles => one!(ProjectsListIgnoredFiles, files::list_ignored),
        Method::ProjectsSearchEntries => one!(ProjectsSearchEntries, files::search),
        Method::ProjectsSearchContents => one!(ProjectsSearchContents, files::search_contents),
        Method::ProjectsReadFile => one!(ProjectsReadFile, files::read),
        Method::ProjectsWriteFile => one!(ProjectsWriteFile, files::write),
        Method::FilesystemBrowse => one!(FilesystemBrowse, files::browse),
        Method::FilesystemGetMetadata => one!(FilesystemGetMetadata, files::metadata),
        Method::WorkspaceListFolders => one!(WorkspaceListFolders, folders::list),
        Method::WorkspaceScanFolders => one!(WorkspaceScanFolders, folders::scan),
        Method::WorkspaceTaskFolder => one!(WorkspaceTaskFolder, folders::task_folder),
        Method::WorkspaceAddTaskFolderRepository => {
            one!(WorkspaceAddTaskFolderRepository, folders::add_repository)
        }
        Method::WorkspaceLayoutCommands => one!(WorkspaceLayoutCommands, folders::layout_commands),
        Method::WorkspaceApproveLayoutCommands => {
            one!(WorkspaceApproveLayoutCommands, folders::approve)
        }
        Method::ServerReportClientActivity => {
            own!(ServerReportClientActivity, git::report_activity)
        }
        Method::SubscribeVcsStatus => many!(SubscribeVcsStatus, git::status),
        Method::SubscribeVcsBranch => many!(SubscribeVcsBranch, git::branch),
        Method::VcsRefreshBranch => one!(VcsRefreshBranch, git::refresh_branch),
        Method::VcsRefreshStatus => one!(VcsRefreshStatus, git::refresh_status),
        Method::VcsPull => one!(VcsPull, git::pull),
        Method::VcsListRefs => one!(VcsListRefs, git::list_refs),
        Method::VcsCreateWorktree => one!(VcsCreateWorktree, git::create_worktree),
        Method::VcsRemoveWorktree => one!(VcsRemoveWorktree, git::remove_worktree),
        Method::VcsCreateRef => one!(VcsCreateRef, git::create_ref),
        Method::VcsSwitchRef => one!(VcsSwitchRef, git::switch_ref),
        Method::VcsInit => one!(VcsInit, git::init),
        Method::GitRunStackedAction => many!(GitRunStackedAction, git::run_stacked),
        Method::GitResolvePullRequest => one!(GitResolvePullRequest, git::resolve_pull_request),
        Method::GitPreparePullRequestThread => {
            one!(GitPreparePullRequestThread, git::prepare_pull_request)
        }
        Method::ReviewGetBranchCommits => one!(ReviewGetBranchCommits, git::branch_commits),
        Method::ReviewGetDiffPreview => one!(ReviewGetDiffPreview, git::diff_preview),
        Method::ReviewGetDiffFileContents => {
            one!(ReviewGetDiffFileContents, git::diff_file_contents)
        }
        Method::TerminalOpen => one!(TerminalOpen, terminals::open),
        Method::TerminalAttach => Box::pin(stream::<m::TerminalAttach, _, _, _>(
            request,
            sink,
            move |input, out| terminals::attach(connection, input, out),
        )),
        Method::TerminalObserve => many!(TerminalObserve, terminals::observe),
        Method::TerminalWrite => own!(TerminalWrite, terminals::write),
        Method::TerminalResize => own!(TerminalResize, terminals::resize),
        Method::TerminalClear => one!(TerminalClear, terminals::clear),
        Method::TerminalClose => one!(TerminalClose, terminals::close),
        Method::SubscribeTerminalMetadata => many!(SubscribeTerminalMetadata, terminals::metadata),
        Method::SourceControlLookupRepository => {
            one!(SourceControlLookupRepository, source_control::lookup)
        }
        Method::SourceControlCloneRepository => {
            one!(SourceControlCloneRepository, source_control::clone)
        }
        Method::SubscribeProjectClones => many!(SubscribeProjectClones, source_control::clones),
        Method::ProjectCloneCancel => one!(ProjectCloneCancel, source_control::cancel_clone),
        Method::ProjectCloneRetry => one!(ProjectCloneRetry, source_control::retry_clone),
        Method::ServerGetUsageSummary => one!(ServerGetUsageSummary, usage::summary),
        Method::ServerRefreshUsageRates => one!(ServerRefreshUsageRates, usage::refresh_rates),
        Method::WorkflowsSubscribe => many!(WorkflowsSubscribe, automation::runs),
        Method::WorkflowsCounts => many!(WorkflowsCounts, automation::counts),
        Method::WorkflowsGet => one!(WorkflowsGet, automation::run),
        Method::WorkflowsAnswer => one!(WorkflowsAnswer, automation::answer),
        Method::WorkflowsResume => one!(WorkflowsResume, automation::resume),
        Method::WorkflowsCancel => one!(WorkflowsCancel, automation::cancel),
        Method::WorkflowsGetDefinition => one!(WorkflowsGetDefinition, automation::definitions),
        Method::WorkflowsSaveDefinition => {
            one!(WorkflowsSaveDefinition, automation::save_definition)
        }
        Method::WorkflowsDeleteDefinition => {
            one!(WorkflowsDeleteDefinition, automation::delete_definition)
        }
        Method::ScheduledTasksSubscribe => many!(ScheduledTasksSubscribe, automation::tasks),
        Method::ScheduledTasksUpsert => one!(ScheduledTasksUpsert, automation::upsert_task),
        Method::ScheduledTasksSetEnabled => {
            one!(ScheduledTasksSetEnabled, automation::enable_task)
        }
        Method::ScheduledTasksDelete => one!(ScheduledTasksDelete, automation::delete_task),
        Method::ScheduledTasksRunNow => one!(ScheduledTasksRunNow, automation::run_task),
        Method::ScheduledTasksRotateWebhookToken => {
            one!(ScheduledTasksRotateWebhookToken, automation::rotate_token)
        }
        Method::ScheduledTasksListWebhookDeliveries => {
            one!(ScheduledTasksListWebhookDeliveries, automation::deliveries)
        }
        Method::ScheduledTasksGetWebhookDelivery => {
            one!(ScheduledTasksGetWebhookDelivery, automation::delivery)
        }
        Method::ServerRunStorageCleanup => one!(ServerRunStorageCleanup, storage::clean),
        Method::ServerGetStorageCleanupReport => {
            many!(ServerGetStorageCleanupReport, storage::reports)
        }
        Method::ServerGetDatabaseStorage => many!(ServerGetDatabaseStorage, storage::database),
        Method::ServerReclaimDatabaseSpace => one!(ServerReclaimDatabaseSpace, storage::reclaim),
        Method::SubscribeWorktreeSetup => many!(SubscribeWorktreeSetup, setup::watch),
        Method::WorktreeSetupCancel => one!(WorktreeSetupCancel, setup::cancel),
        Method::AssetsCreateUrl => one!(AssetsCreateUrl, assets::create_url),
        Method::AssetsPersistChatAttachments => {
            one!(AssetsPersistChatAttachments, assets::persist)
        }
        Method::AttachmentsCreateUploadUrl => {
            one!(AttachmentsCreateUploadUrl, assets::create_upload_url)
        }
        Method::AttachmentsDelete => one!(AttachmentsDelete, assets::delete),
        Method::ServerDiscoverSourceControl => {
            one!(ServerDiscoverSourceControl, discovery::discover)
        }
        Method::ShellOpenInEditor => one!(ShellOpenInEditor, machine::open_in_editor),
        Method::ServerGetHostResources => one!(ServerGetHostResources, machine::resources),
        Method::ServerGetProcessDiagnostics => {
            one!(ServerGetProcessDiagnostics, machine::diagnostics)
        }
        Method::ServerGetProcessResourceHistory => {
            one!(ServerGetProcessResourceHistory, machine::process_history)
        }
        Method::ServerGetResourceTelemetryHistory => {
            one!(ServerGetResourceTelemetryHistory, machine::history)
        }
        Method::ServerRetryResourceTelemetry => one!(ServerRetryResourceTelemetry, machine::retry),
        Method::ServerSignalProcess => one!(ServerSignalProcess, machine::signal),
        Method::SubscribeResourceTelemetry => {
            many!(SubscribeResourceTelemetry, machine::watch_processes)
        }
        Method::SubscribeDiscoveredLocalServers => {
            many!(SubscribeDiscoveredLocalServers, machine::local_servers)
        }
        Method::PreviewStopLocalServer => one!(PreviewStopLocalServer, machine::stop_local_server),
        Method::PreviewOpen => one!(PreviewOpen, preview::open),
        Method::PreviewResize => one!(PreviewResize, preview::resize),
        Method::PreviewAdjust => one!(PreviewAdjust, preview::adjust),
        Method::PreviewClose => one!(PreviewClose, preview::close),
        Method::PreviewList => one!(PreviewList, preview::list),
        Method::PreviewClearProfile => one!(PreviewClearProfile, preview::clear_profile),
        Method::PreviewReportProfiles => own!(PreviewReportProfiles, preview::report_profiles),
        Method::PreviewReportStatus => one!(PreviewReportStatus, preview::report_status),
        Method::SubscribePreviewEvents => many!(SubscribePreviewEvents, preview::events),
        Method::DeviceList => one!(DeviceList, device::list),
        Method::DeviceOpen => one!(DeviceOpen, device::open),
        Method::DeviceClose => one!(DeviceClose, device::close),
        Method::DeviceShutdown => one!(DeviceShutdown, device::shutdown),
        Method::DeviceDetail => one!(DeviceDetail, device::detail),
        Method::DeviceElements => one!(DeviceElements, device::elements),
        Method::DeviceAction => one!(DeviceAction, device::action),
        Method::SubscribeDeviceState => many!(SubscribeDeviceState, device::states),
        Method::ProjectsMutate => one!(ProjectsMutate, projects::mutate),
        Method::ProjectsEnsureScratch => one!(ProjectsEnsureScratch, projects::ensure_scratch),
        Method::ProjectsCreateNew => one!(ProjectsCreateNew, projects::create_new),
        Method::ProjectsCreateFromThread => {
            one!(ProjectsCreateFromThread, projects::from_thread)
        }
        Method::ProjectCloneStart => one!(ProjectCloneStart, projects::start_clone),
        Method::ThreadsMoveWorkspace => one!(ThreadsMoveWorkspace, projects::move_workspace),
        Method::DispatchCommand => one!(DispatchCommand, commands::dispatch),
        Method::ForceStopThread => one!(ForceStopThread, orchestration::force_stop),
        Method::StopWorkflow => one!(StopWorkflow, orchestration::stop_workflow),
        Method::GetNativeChildWork => one!(GetNativeChildWork, orchestration::native_child_work),
        Method::GetTurnDiff => one!(GetTurnDiff, orchestration::turn_diff),
        Method::GetFullThreadDiff => one!(GetFullThreadDiff, orchestration::thread_diff),
        Method::GetWorkflowScript => one!(GetWorkflowScript, orchestration::workflow_script),
        Method::GetWorktreeThreadIds => {
            one!(GetWorktreeThreadIds, orchestration::worktree_threads)
        }
        Method::SecretsAnswerRequest => one!(SecretsAnswerRequest, secrets::answer),
        Method::SecretsStorePasted => one!(SecretsStorePasted, secrets::store_pasted),
        Method::ServerRefreshProviders => one!(ServerRefreshProviders, providers::refresh),
        Method::ServerUpdateProvider => one!(ServerUpdateProvider, providers::update),
        Method::ProviderConsumeResetCredit => {
            one!(ProviderConsumeResetCredit, providers::consume_reset_credit)
        }
        Method::ServerGetProviderRuntimeModeLimits => {
            one!(
                ServerGetProviderRuntimeModeLimits,
                providers::runtime_mode_limits
            )
        }
        Method::ProviderAuthStart => one!(ProviderAuthStart, providers::start_sign_in),
        Method::ProviderAuthComplete => one!(ProviderAuthComplete, providers::complete_sign_in),
        Method::ProviderAuthRespond => one!(ProviderAuthRespond, providers::respond_to_sign_in),
        Method::ProviderAuthCancel => one!(ProviderAuthCancel, providers::cancel_sign_in),
        Method::ProviderAuthRemoveMethod => {
            one!(ProviderAuthRemoveMethod, providers::remove_sign_in_method)
        }
        Method::ProviderAuthLogout => one!(ProviderAuthLogout, providers::sign_out),
        Method::ProviderAuthSubscribe => many!(ProviderAuthSubscribe, providers::sign_in_states),
        Method::ProviderInstallStart => one!(ProviderInstallStart, providers::start_install),
        Method::ProviderInstallCancel => one!(ProviderInstallCancel, providers::cancel_install),
        Method::ProviderInstallRemove => one!(ProviderInstallRemove, providers::remove_install),
        Method::ProviderInstallSubscribe => {
            many!(ProviderInstallSubscribe, providers::install_states)
        }
        Method::LaunchThread => one!(LaunchThread, launch::launch),
        Method::ThreadHandoffOptions => one!(ThreadHandoffOptions, moves::options),
        Method::ThreadHandoffStart => one!(ThreadHandoffStart, moves::start),
        Method::ThreadHandoffCancel => one!(ThreadHandoffCancel, moves::cancel),
        Method::PeersOffer => many!(PeersOffer, peers::offer),
        Method::PeersPassOn => one!(PeersPassOn, peers::pass_on),
        Method::ServerGetQuitEffects => own!(ServerGetQuitEffects, quit::effects),
        Method::ServerGetBackgroundService => one!(ServerGetBackgroundService, service::state),
        Method::ServerSetBackgroundService => one!(ServerSetBackgroundService, service::change),
        Method::OrcaScan => one!(OrcaScan, orca::scan),
        Method::OrcaImport => many!(OrcaImport, orca::import),
        Method::ProgramsScan => one!(ProgramsScan, orca::scan_programs),
        Method::ProgramsImport => many!(ProgramsImport, orca::import_programs),
        Method::ToolsAgentMcpServers
        | Method::McpServerIcons
        | Method::McpGatewayServers
        | Method::McpGatewaySignInStart
        | Method::McpGatewaySignInComplete
        | Method::McpGatewaySignOut
        | Method::ProviderMcpSignInStart
        | Method::ProviderMcpSignInComplete => mcp::call(&server, method, request),
        _ => Box::pin(std::future::ready(not_available(method))),
    }
}
