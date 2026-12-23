//! The method table: which method exists and what answers it.

mod config;
mod files;
mod folders;
mod git;
mod source_control;
mod terminals;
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
            Box::pin(unary::<m::$method, _, _, _, _>(request, move |input| $work(server, input)))
        };
    }
    macro_rules! many {
        ($method:ident, $work:expr) => {
            Box::pin(stream::<m::$method, _, _, _>(request, sink, move |input, out| {
                $work(server, input, out)
            }))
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
        _ => Box::pin(std::future::ready(not_available(method))),
    }
}
