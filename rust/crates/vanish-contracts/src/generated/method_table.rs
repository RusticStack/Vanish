//! Every RPC method with its input, output, stream and error types.

use crate::*;
use indexmap::IndexMap;

rpc_methods! {
/// `issues.list`
IssuesList = "issues.list", Unary, IssueListInput => IssueListResult, IssuesListError;
/// `issues.summaries`
IssuesSummaries = "issues.summaries", Unary, IssueSummariesInput => Vec<IssueSummary>, IssuesListError;
/// `issues.detail`
IssuesDetail = "issues.detail", Unary, IssueDetailInput => IssueDetail, IssuesListError;
/// `issues.comments`
IssuesComments = "issues.comments", Unary, IssueCommentsPageInput => IssueCommentsPage, IssuesListError;
/// `issues.templates`
IssuesTemplates = "issues.templates", Unary, IssueScopeRef => IssueTemplateList, IssuesListError;
/// `issues.candidates`
IssuesCandidates = "issues.candidates", Unary, IssueCandidatesInput => IssueCandidates, IssuesListError;
/// `issues.linkedThreads`
IssuesLinkedThreads = "issues.linkedThreads", Unary, ThreadIssueKey => IssueLinkedThreadsResult, IssuesListError;
/// `issues.create`
IssuesCreate = "issues.create", Unary, IssueCreateInput => IssueCreateResult, IssuesListError;
/// `issues.comment`
IssuesComment = "issues.comment", Unary, IssueCommentInput => (), IssuesListError;
/// `issues.update`
IssuesUpdate = "issues.update", Unary, IssueUpdateInput => (), IssuesListError;
/// `issues.setState`
IssuesSetState = "issues.setState", Unary, IssueSetStateInput => (), IssuesListError;
/// `issues.react`
IssuesReact = "issues.react", Unary, IssueReactionInput => (), IssuesListError;
/// `server.probe`
ServerProbe = "server.probe", Unary, Empty => ServerProbeOutput, Never;
/// `server.getConfig`
ServerGetConfig = "server.getConfig", Unary, Empty => ServerConfig, ServerGetConfigError;
/// `server.refreshProviders`
ServerRefreshProviders = "server.refreshProviders", Unary, ServerRefreshProvidersInput => ServerProviderUpdatedPayload, ProviderSetupError;
/// `tools.list`
ToolsList = "tools.list", Unary, AgentToolsListInput => AgentToolsList, ToolsListError;
/// `tools.agentMcpServers`
ToolsAgentMcpServers = "tools.agentMcpServers", Unary, Empty => AgentMcpServers, Never;
/// `server.updateProvider`
ServerUpdateProvider = "server.updateProvider", Unary, ServerProviderUpdateInput => ServerProviderUpdatedPayload, ServerProviderUpdateError;
/// `provider.consumeResetCredit`
ProviderConsumeResetCredit = "provider.consumeResetCredit", Unary, ProviderConsumeResetCreditInput => ProviderConsumeResetCreditResult, ProviderSetupError;
/// `provider.auth.start`
ProviderAuthStart = "provider.auth.start", Unary, ProviderAuthStartInput => ProviderAuthState, ProviderSetupError;
/// `provider.auth.complete`
ProviderAuthComplete = "provider.auth.complete", Unary, ProviderAuthCompleteInput => ProviderAuthState, ProviderSetupError;
/// `provider.chatgpt.reconnect-profile`
ChatGptReconnectProfile = "provider.chatgpt.reconnect-profile", Unary, ChatGptReconnectProfileInput => Option<ChatGptReconnectProfile>, ProviderSetupError;
/// `provider.chatgpt.import-profile`
ChatGptImportProfile = "provider.chatgpt.import-profile", Unary, ChatGptImportProfileInput => ProviderAuthState, ProviderSetupError;
/// `provider.chatgpt.handoff.subscribe`
ChatGptHandoffSubscribe = "provider.chatgpt.handoff.subscribe", Stream, ChatGptHandoffInput => ChatGptHandoffState, ProviderSetupError;
/// `provider.auth.respond`
ProviderAuthRespond = "provider.auth.respond", Unary, ProviderAuthRespondInput => ProviderAuthState, ProviderSetupError;
/// `provider.auth.cancel`
ProviderAuthCancel = "provider.auth.cancel", Unary, ProviderAuthCancelInput => ProviderAuthState, ProviderSetupError;
/// `provider.auth.removeMethod`
ProviderAuthRemoveMethod = "provider.auth.removeMethod", Unary, ProviderAuthRemoveMethodInput => ProviderAuthState, ProviderSetupError;
/// `provider.auth.logout`
ProviderAuthLogout = "provider.auth.logout", Unary, ProviderSetupInput => ProviderAuthState, ProviderSetupError;
/// `provider.auth.subscribe`
ProviderAuthSubscribe = "provider.auth.subscribe", Stream, ProviderSetupInput => ProviderAuthState, ProviderSetupError;
/// `provider.install.start`
ProviderInstallStart = "provider.install.start", Unary, ProviderSetupInput => ProviderInstallState, ProviderSetupError;
/// `provider.install.cancel`
ProviderInstallCancel = "provider.install.cancel", Unary, ProviderInstallCancelInput => ProviderInstallState, ProviderSetupError;
/// `provider.install.subscribe`
ProviderInstallSubscribe = "provider.install.subscribe", Stream, ProviderSetupInput => ProviderInstallState, ProviderSetupError;
/// `provider.install.remove`
ProviderInstallRemove = "provider.install.remove", Unary, ProviderSetupInput => ProviderInstallState, ProviderSetupError;
/// `server.updateServer`
ServerUpdateServer = "server.updateServer", Unary, ServerSelfUpdateInput => ServerSelfUpdateResult, ServerSelfUpdateError;
/// `server.getNpmRelease`
ServerGetNpmRelease = "server.getNpmRelease", Unary, ServerNpmReleaseInput => Option<ServerNpmRelease>, ServerNpmReleaseError;
/// `server.updateServerWithProgress`
ServerUpdateServerWithProgress = "server.updateServerWithProgress", Stream, ServerSelfUpdateInput => ServerSelfUpdateProgressEvent, ServerSelfUpdateError;
/// `server.commitDesktopUpdate`
ServerCommitDesktopUpdate = "server.commitDesktopUpdate", Unary, DesktopUpdateCommitInput => ServerSelfUpdateResult, ServerSelfUpdateError;
/// `server.upsertKeybinding`
ServerUpsertKeybinding = "server.upsertKeybinding", Unary, ServerUpsertKeybindingInput => ServerRemoveKeybindingResult, KeybindingsConfigError;
/// `server.removeKeybinding`
ServerRemoveKeybinding = "server.removeKeybinding", Unary, ServerRemoveKeybindingInput => ServerRemoveKeybindingResult, KeybindingsConfigError;
/// `server.runStorageCleanup`
ServerRunStorageCleanup = "server.runStorageCleanup", Unary, Empty => StorageCleanupReport, ServerSettingsError;
/// `server.getStorageCleanupReport`
ServerGetStorageCleanupReport = "server.getStorageCleanupReport", Stream, Empty => Option<StorageCleanupReport>, Never;
/// `server.getDatabaseStorage`
ServerGetDatabaseStorage = "server.getDatabaseStorage", Stream, Empty => Option<DatabaseStorageStatus>, Never;
/// `server.getSettings`
ServerGetSettings = "server.getSettings", Unary, Empty => ServerSettings, ServerSettingsError;
/// `server.reclaimDatabaseSpace`
ServerReclaimDatabaseSpace = "server.reclaimDatabaseSpace", Unary, Empty => (), DatabaseReclaimError;
/// `server.updateSettings`
ServerUpdateSettings = "server.updateSettings", Unary, ServerUpdateSettingsInput => ServerSettingsUpdateResult, ServerSettingsError;
/// `peerLinks.list`
PeerLinksList = "peerLinks.list", Unary, Empty => PeerLinksListOutput, PeerLinkError;
/// `peerLinks.names`
PeerLinksNames = "peerLinks.names", Unary, Empty => PeerLinksNamesOutput, PeerLinkError;
/// `threadHandoff.options`
ThreadHandoffOptions = "threadHandoff.options", Unary, ThreadHandoffOptionsInput => ThreadHandoffOptionsOutput, ThreadHandoffError;
/// `threadHandoff.start`
ThreadHandoffStart = "threadHandoff.start", Unary, ThreadHandoffStartInput => OrchestrationV2ThreadHandoff, ThreadHandoffError;
/// `threadHandoff.cancel`
ThreadHandoffCancel = "threadHandoff.cancel", Unary, ThreadHandoffCancelInput => Empty, ThreadHandoffError;
/// `threadHandoff.adopt`
ThreadHandoffAdopt = "threadHandoff.adopt", Unary, ThreadHandoffAdoptInput => Empty, ThreadHandoffError;
/// `peerLinks.link`
PeerLinksLink = "peerLinks.link", Unary, PeerLinkCreateInput => PeerLink, PeerLinkError;
/// `peerLinks.unlink`
PeerLinksUnlink = "peerLinks.unlink", Unary, PeerLinkRemoveInput => PeerLinkRemoveResult, PeerLinkError;
/// `peerLinks.answerRequest`
PeerLinksAnswerRequest = "peerLinks.answerRequest", Unary, PeerLinkRequestAnswerInput => (), PeerLinkRequestError;
/// `peerLinks.subscribeThread`
PeerLinksSubscribeThread = "peerLinks.subscribeThread", Stream, PeerLinkSubscribeThreadInput => OrchestrationV2ThreadStreamItem, PeerLinkThreadReadError;
/// `peerLinks.threadHistoryPage`
PeerLinksThreadHistoryPage = "peerLinks.threadHistoryPage", Unary, PeerLinkThreadHistoryInput => OrchestrationV2ThreadHistoryPage, PeerLinkThreadReadError;
/// `peerLinks.threadItem`
PeerLinksThreadItem = "peerLinks.threadItem", Unary, PeerLinkThreadItemInput => OrchestrationV2GetTurnItemResult, PeerLinkThreadReadError;
/// `server.discoverSourceControl`
ServerDiscoverSourceControl = "server.discoverSourceControl", Unary, Empty => SourceControlDiscoveryResult, Never;
/// `server.checkSecretSource`
ServerCheckSecretSource = "server.checkSecretSource", Unary, ServerCheckSecretSourceInput => SecretSourceCheckResult, Never;
/// `server.getProviderRuntimeModeLimits`
ServerGetProviderRuntimeModeLimits = "server.getProviderRuntimeModeLimits", Unary, ProviderRuntimeModeLimitsInput => ProviderRuntimeModeLimitsResult, Never;
/// `server.getTraceDiagnostics`
ServerGetTraceDiagnostics = "server.getTraceDiagnostics", Unary, Empty => ServerTraceDiagnosticsResult, Never;
/// `server.getProcessDiagnostics`
ServerGetProcessDiagnostics = "server.getProcessDiagnostics", Unary, Empty => ServerProcessDiagnosticsResult, Never;
/// `server.getHostResources`
ServerGetHostResources = "server.getHostResources", Unary, Empty => HostResourcesSnapshot, Never;
/// `server.getProcessResourceHistory`
ServerGetProcessResourceHistory = "server.getProcessResourceHistory", Unary, ServerProcessResourceHistoryInput => ServerProcessResourceHistoryResult, Never;
/// `server.getResourceTelemetryHistory`
ServerGetResourceTelemetryHistory = "server.getResourceTelemetryHistory", Unary, ResourceTelemetryHistoryInput => ResourceTelemetryHistory, Never;
/// `server.retryResourceTelemetry`
ServerRetryResourceTelemetry = "server.retryResourceTelemetry", Unary, Empty => ResourceTelemetryRetryResult, Never;
/// `server.checkOtlpEndpoint`
ServerCheckOtlpEndpoint = "server.checkOtlpEndpoint", Unary, OtlpEndpointCheckInput => OtlpEndpointCheckResult, Never;
/// `server.listTextGeneratorModels`
ServerListTextGeneratorModels = "server.listTextGeneratorModels", Unary, ListTextGeneratorModelsInput => ListTextGeneratorModelsResult, TextGeneratorError;
/// `server.prepareTriage`
ServerPrepareTriage = "server.prepareTriage", Unary, ServerPrepareTriageInput => ServerPrepareTriageResult, ServerPrepareTriageError;
/// `server.getUsageSummary`
ServerGetUsageSummary = "server.getUsageSummary", Unary, UsageSummaryInput => UsageSummary, UsageReadError;
/// `server.refreshUsageRates`
ServerRefreshUsageRates = "server.refreshUsageRates", Unary, Empty => UsagePricing, Never;
/// `server.signalProcess`
ServerSignalProcess = "server.signalProcess", Unary, ServerSignalProcessInput => ServerSignalProcessResult, Never;
/// `workflows.subscribe`
WorkflowsSubscribe = "workflows.subscribe", Stream, WorkflowRunsSubscribeInput => WorkflowRunsUpdate, Never;
/// `workflows.counts`
WorkflowsCounts = "workflows.counts", Stream, WorkflowRunsSubscribeInput => WorkflowCounts, Never;
/// `workflows.get`
WorkflowsGet = "workflows.get", Unary, WorkflowRunGetInput => WorkflowRunDetail, WorkflowRequestError;
/// `workflows.about`
WorkflowsAbout = "workflows.about", Unary, WorkflowRunsAboutInput => WorkflowRunsAbout, WorkflowRequestError;
/// `workflows.answer`
WorkflowsAnswer = "workflows.answer", Unary, WorkflowAnswerInput => (), WorkflowRequestError;
/// `workflows.resume`
WorkflowsResume = "workflows.resume", Unary, WorkflowRunResumeInput => (), WorkflowRequestError;
/// `workflows.cancel`
WorkflowsCancel = "workflows.cancel", Unary, WorkflowRunCancelInput => (), WorkflowRequestError;
/// `workflows.getDefinition`
WorkflowsGetDefinition = "workflows.getDefinition", Unary, Empty => WorkflowDefinitionFiles, Never;
/// `workflows.saveDefinition`
WorkflowsSaveDefinition = "workflows.saveDefinition", Unary, WorkflowDefinitionSaveInput => WorkflowDefinitionChangeResult, Never;
/// `workflows.deleteDefinition`
WorkflowsDeleteDefinition = "workflows.deleteDefinition", Unary, WorkflowDefinitionDeleteInput => WorkflowDefinitionChangeResult, Never;
/// `scheduledTasks.subscribe`
ScheduledTasksSubscribe = "scheduledTasks.subscribe", Stream, Empty => ScheduledTaskListResult, ScheduledTaskError;
/// `scheduledTasks.upsert`
ScheduledTasksUpsert = "scheduledTasks.upsert", Unary, ScheduledTaskUpsertInput => ScheduledTaskMutationResult, ScheduledTaskError;
/// `scheduledTasks.setEnabled`
ScheduledTasksSetEnabled = "scheduledTasks.setEnabled", Unary, ScheduledTaskSetEnabledInput => ScheduledTaskMutationResult, ScheduledTaskError;
/// `scheduledTasks.delete`
ScheduledTasksDelete = "scheduledTasks.delete", Unary, ScheduledTaskDeleteInput => ScheduledTaskDeleteResult, ScheduledTaskError;
/// `scheduledTasks.runNow`
ScheduledTasksRunNow = "scheduledTasks.runNow", Unary, ScheduledTaskRunNowInput => ScheduledTaskRunNowResult, ScheduledTaskError;
/// `scheduledTasks.rotateWebhookToken`
ScheduledTasksRotateWebhookToken = "scheduledTasks.rotateWebhookToken", Unary, ScheduledTaskRotateWebhookTokenInput => ScheduledTaskMutationResult, ScheduledTaskError;
/// `secrets.answerRequest`
SecretsAnswerRequest = "secrets.answerRequest", Unary, SecretRequestAnswerInput => (), SecretRequestError;
/// `secrets.storePasted`
SecretsStorePasted = "secrets.storePasted", Unary, SecretStorePastedInput => SecretStorePastedResult, SecretRequestError;
/// `scheduledTasks.listWebhookDeliveries`
ScheduledTasksListWebhookDeliveries = "scheduledTasks.listWebhookDeliveries", Unary, ScheduledTaskListWebhookDeliveriesInput => ScheduledTaskListWebhookDeliveriesResult, ScheduledTaskError;
/// `scheduledTasks.getWebhookDelivery`
ScheduledTasksGetWebhookDelivery = "scheduledTasks.getWebhookDelivery", Unary, ScheduledTaskGetWebhookDeliveryInput => ScheduledTaskGetWebhookDeliveryResult, ScheduledTaskError;
/// `server.reportClientActivity`
ServerReportClientActivity = "server.reportClientActivity", Unary, ClientActivityReportInput => (), Never;
/// `pullRequests.list`
PullRequestsList = "pullRequests.list", Unary, PullRequestListInput => PullRequestListResult, PullRequestsListError;
/// `pullRequests.listStats`
PullRequestsListStats = "pullRequests.listStats", Unary, PullRequestListStatsInput => PullRequestListStatsResult, PullRequestsListError;
/// `pullRequests.filterOptions`
PullRequestsFilterOptions = "pullRequests.filterOptions", Unary, PullRequestFilterOptionsInput => PullRequestFilterOptions, PullRequestsListError;
/// `pullRequests.summary`
PullRequestsSummary = "pullRequests.summary", Unary, PullRequestRef => PullRequestSummary, PullRequestsListError;
/// `pullRequests.routing`
PullRequestsRouting = "pullRequests.routing", Unary, PullRequestRef => PullRequestRoutingResult, PullRequestsListError;
/// `pullRequests.routingIdentity`
PullRequestsRoutingIdentity = "pullRequests.routingIdentity", Unary, PullRequestRoutingIdentityInput => PullRequestRoutingIdentityResult, PullRequestsListError;
/// `pullRequests.stack`
PullRequestsStack = "pullRequests.stack", Unary, PullRequestRef => Option<PullRequestStack>, PullRequestsListError;
/// `pullRequests.linkedThreads`
PullRequestsLinkedThreads = "pullRequests.linkedThreads", Unary, PullRequestRef => PullRequestLinkedThreadsResult, PullRequestsListError;
/// `pullRequests.detail`
PullRequestsDetail = "pullRequests.detail", Unary, PullRequestRef => PullRequestDetail, PullRequestsListError;
/// `pullRequests.preview`
PullRequestsPreview = "pullRequests.preview", Unary, PullRequestRef => PullRequestPreview, PullRequestsListError;
/// `pullRequests.checks`
PullRequestsChecks = "pullRequests.checks", Unary, PullRequestRef => Option<PullRequestChecks>, PullRequestsListError;
/// `pullRequests.activity`
PullRequestsActivity = "pullRequests.activity", Unary, PullRequestRef => PullRequestActivity, PullRequestsListError;
/// `pullRequests.artifacts`
PullRequestsArtifacts = "pullRequests.artifacts", Unary, PullRequestArtifactsInput => PullRequestArtifacts, PullRequestsListError;
/// `pullRequests.reviewGuide`
PullRequestsReviewGuide = "pullRequests.reviewGuide", Unary, PullRequestRef => PullRequestReviewGuideResult, PullRequestsListError;
/// `pullRequests.generateReviewGuide`
PullRequestsGenerateReviewGuide = "pullRequests.generateReviewGuide", Unary, PullRequestRef => PullRequestReviewGuideResult, PullRequestsListError;
/// `pullRequests.threadComments`
PullRequestsThreadComments = "pullRequests.threadComments", Unary, PullRequestThreadCommentsInput => PullRequestThreadCommentsResult, PullRequestsListError;
/// `pullRequests.diffFileContents`
PullRequestsDiffFileContents = "pullRequests.diffFileContents", Unary, PullRequestDiffFileContentsInput => PullRequestDiffFileContentsResult, PullRequestsListError;
/// `pullRequests.filesViewed`
PullRequestsFilesViewed = "pullRequests.filesViewed", Unary, PullRequestRef => PullRequestFilesViewedResult, PullRequestsListError;
/// `pullRequests.changeBreakdown`
PullRequestsChangeBreakdown = "pullRequests.changeBreakdown", Unary, PullRequestRef => Option<PullRequestChangeBreakdown>, PullRequestsListError;
/// `pullRequests.setFilesViewed`
PullRequestsSetFilesViewed = "pullRequests.setFilesViewed", Unary, PullRequestSetFilesViewedInput => (), PullRequestsListError;
/// `pullRequests.runAction`
PullRequestsRunAction = "pullRequests.runAction", Unary, PullRequestActionInput => PullRequestSummary, PullRequestsListError;
/// `pullRequests.update`
PullRequestsUpdate = "pullRequests.update", Unary, PullRequestUpdateInput => (), PullRequestsListError;
/// `pullRequests.comment`
PullRequestsComment = "pullRequests.comment", Unary, PullRequestCommentInput => (), PullRequestsListError;
/// `pullRequests.updateComment`
PullRequestsUpdateComment = "pullRequests.updateComment", Unary, PullRequestCommentUpdateInput => (), PullRequestsListError;
/// `pullRequests.submitReview`
PullRequestsSubmitReview = "pullRequests.submitReview", Unary, PullRequestSubmitReviewInput => (), PullRequestsListError;
/// `pullRequests.replyToThread`
PullRequestsReplyToThread = "pullRequests.replyToThread", Unary, PullRequestThreadReplyInput => (), PullRequestsListError;
/// `pullRequests.setThreadResolution`
PullRequestsSetThreadResolution = "pullRequests.setThreadResolution", Unary, PullRequestThreadResolutionInput => (), PullRequestsListError;
/// `pullRequests.setReaction`
PullRequestsSetReaction = "pullRequests.setReaction", Unary, PullRequestReactionInput => (), PullRequestsListError;
/// `pullRequests.invalidate`
PullRequestsInvalidate = "pullRequests.invalidate", Unary, PullRequestInvalidateInput => (), PullRequestsListError;
/// `pullRequests.reportState`
PullRequestsReportState = "pullRequests.reportState", Unary, PullRequestReportStateInput => (), PullRequestsListError;
/// `pullRequests.subscribeRefreshes`
PullRequestsSubscribeRefreshes = "pullRequests.subscribeRefreshes", Stream, PullRequestSubscribeRefreshesInput => PullRequestRefreshSignal, Never;
/// `pullRequests.subscribeLinkedThreadRefreshes`
PullRequestsSubscribeLinkedThreadRefreshes = "pullRequests.subscribeLinkedThreadRefreshes", Stream, Empty => u64, Never;
/// `pullRequests.reviewerCandidates`
PullRequestsReviewerCandidates = "pullRequests.reviewerCandidates", Unary, PullRequestReviewerCandidatesInput => PullRequestReviewerCandidateList, PullRequestsListError;
/// `pullRequests.requestReviewers`
PullRequestsRequestReviewers = "pullRequests.requestReviewers", Unary, PullRequestReviewerRequestInput => (), PullRequestsListError;
/// `pullRequests.labelCandidates`
PullRequestsLabelCandidates = "pullRequests.labelCandidates", Unary, PullRequestRef => PullRequestLabelCandidateList, PullRequestsListError;
/// `pullRequests.setLabels`
PullRequestsSetLabels = "pullRequests.setLabels", Unary, PullRequestLabelChangeInput => (), PullRequestsListError;
/// `sourceControl.lookupRepository`
SourceControlLookupRepository = "sourceControl.lookupRepository", Unary, SourceControlRepositoryLookupInput => SourceControlRepositoryInfo, SourceControlRepositoryError;
/// `sourceControl.cloneRepository`
SourceControlCloneRepository = "sourceControl.cloneRepository", Unary, SourceControlCloneRepositoryInput => SourceControlCloneRepositoryResult, SourceControlRepositoryError;
/// `sourceControl.publishRepository`
SourceControlPublishRepository = "sourceControl.publishRepository", Unary, SourceControlPublishRepositoryInput => SourceControlPublishRepositoryResult, SourceControlRepositoryError;
/// `sourceControl.publishHost`
SourceControlPublishHost = "sourceControl.publishHost", Unary, SourceControlPublishHostInput => SourceControlPublishHostResult, SourceControlRepositoryError;
/// `sourceControl.signInStart`
SourceControlSignInStart = "sourceControl.signInStart", Unary, SourceControlSignInInput => SourceControlSignInPrompt, SourceControlSignInError;
/// `sourceControl.signInWait`
SourceControlSignInWait = "sourceControl.signInWait", Unary, SourceControlSignInInput => SourceControlSignInResult, SourceControlSignInError;
/// `sourceControl.signInCancel`
SourceControlSignInCancel = "sourceControl.signInCancel", Unary, SourceControlSignInInput => (), SourceControlSignInError;
/// `sourceControl.appAccess`
SourceControlAppAccess = "sourceControl.appAccess", Unary, SourceControlAppAccessInput => SourceControlAppAccess, Never;
/// `sourceControl.starred`
SourceControlStarred = "sourceControl.starred", Unary, SourceControlStarredInput => bool, Never;
/// `sourceControl.star`
SourceControlStar = "sourceControl.star", Unary, SourceControlStarredInput => bool, Never;
/// `projectClone.start`
ProjectCloneStart = "projectClone.start", Unary, ProjectCloneStartInput => ProjectCloneStartResult, ProjectCloneStartError;
/// `projectClone.cancel`
ProjectCloneCancel = "projectClone.cancel", Unary, ProjectCloneActionInput => ProjectCloneActionResult, Never;
/// `projectClone.retry`
ProjectCloneRetry = "projectClone.retry", Unary, ProjectCloneActionInput => ProjectCloneActionResult, SourceControlRepositoryError;
/// `subscribeProjectClones`
SubscribeProjectClones = "subscribeProjectClones", Stream, Empty => Vec<ProjectCloneSnapshot>, Never;
/// `projects.listEntries`
ProjectsListEntries = "projects.listEntries", Unary, ProjectListEntriesInput => ProjectListEntriesResult, ProjectListEntriesError;
/// `projects.listIgnoredFiles`
ProjectsListIgnoredFiles = "projects.listIgnoredFiles", Unary, ProjectListIgnoredFilesInput => ProjectListIgnoredFilesResult, ProjectListEntriesError;
/// `projects.readFile`
ProjectsReadFile = "projects.readFile", Unary, ProjectReadFileInput => ProjectReadFileResult, ProjectReadFileError;
/// `projects.searchContents`
ProjectsSearchContents = "projects.searchContents", Unary, ProjectSearchContentsInput => ProjectSearchContentsResult, ProjectSearchContentsError;
/// `projects.searchEntries`
ProjectsSearchEntries = "projects.searchEntries", Unary, ProjectSearchEntriesInput => ProjectSearchEntriesResult, ProjectSearchEntriesError;
/// `projects.ensureScratch`
ProjectsEnsureScratch = "projects.ensureScratch", Unary, Empty => ProjectEnsureScratchResult, OrchestrationDispatchCommandError;
/// `projects.createNew`
ProjectsCreateNew = "projects.createNew", Unary, ProjectCreateNewInput => ProjectCreateNewResult, OrchestrationDispatchCommandError;
/// `projects.createFromThread`
ProjectsCreateFromThread = "projects.createFromThread", Unary, ProjectCreateFromThreadInput => ProjectCreateFromThreadResult, OrchestrationDispatchCommandError;
/// `threads.moveWorkspace`
ThreadsMoveWorkspace = "threads.moveWorkspace", Unary, ThreadsMoveWorkspaceInput => ThreadsMoveWorkspaceOutput, OrchestrationDispatchCommandError;
/// `projects.writeFile`
ProjectsWriteFile = "projects.writeFile", Unary, ProjectWriteFileInput => ProjectWriteFileResult, ProjectWriteFileError;
/// `projects.mutate`
ProjectsMutate = "projects.mutate", Unary, ProjectMutation => Project, ProjectMutationError;
/// `shell.openInEditor`
ShellOpenInEditor = "shell.openInEditor", Unary, LaunchEditorInput => (), ShellOpenInEditorError;
/// `filesystem.browse`
FilesystemBrowse = "filesystem.browse", Unary, FilesystemBrowseInput => FilesystemBrowseResult, FilesystemBrowseError;
/// `workspace.listFolders`
WorkspaceListFolders = "workspace.listFolders", Unary, WorkspaceListFoldersInput => WorkspaceListFoldersResult, WorkspaceFoldersError;
/// `workspace.scanFolders`
WorkspaceScanFolders = "workspace.scanFolders", Unary, WorkspaceScanFoldersInput => WorkspaceScanFoldersResult, WorkspaceFoldersError;
/// `workspace.taskFolder`
WorkspaceTaskFolder = "workspace.taskFolder", Unary, WorkspaceTaskFolderInput => WorkspaceTaskFolderResult, TaskFolderError;
/// `workspace.addTaskFolderRepository`
WorkspaceAddTaskFolderRepository = "workspace.addTaskFolderRepository", Unary, WorkspaceAddTaskFolderRepositoryInput => TaskFolder, TaskFolderError;
/// `workspace.layoutCommands`
WorkspaceLayoutCommands = "workspace.layoutCommands", Unary, WorkspaceLayoutCommandsInput => WorkspaceLayoutCommandsResult, TaskFolderError;
/// `workspace.approveLayoutCommands`
WorkspaceApproveLayoutCommands = "workspace.approveLayoutCommands", Unary, WorkspaceApproveLayoutCommandsInput => WorkspaceLayoutCommandsResult, TaskFolderError;
/// `filesystem.getMetadata`
FilesystemGetMetadata = "filesystem.getMetadata", Unary, FilesystemGetMetadataInput => FilesystemGetMetadataResult, Never;
/// `agentSessions.scan`
AgentSessionsScan = "agentSessions.scan", Unary, Empty => AgentSessionScanResult, AgentSessionScanError;
/// `agentSessions.import`
AgentSessionsImport = "agentSessions.import", Unary, AgentSessionImportInput => AgentSessionImportResult, AgentSessionsImportError;
/// `assets.createUrl`
AssetsCreateUrl = "assets.createUrl", Unary, AssetCreateUrlInput => AssetCreateUrlResult, AssetsCreateUrlError;
/// `assets.persistChatAttachments`
AssetsPersistChatAttachments = "assets.persistChatAttachments", Unary, PersistChatAttachmentsInput => PersistChatAttachmentsResult, PersistChatAttachmentsError;
/// `attachments.createUploadUrl`
AttachmentsCreateUploadUrl = "attachments.createUploadUrl", Unary, AttachmentCreateUploadUrlInput => AttachmentCreateUploadUrlResult, AttachmentUploadSigningKeyError;
/// `attachments.delete`
AttachmentsDelete = "attachments.delete", Unary, AttachmentDeleteInput => (), Never;
/// `mcpApps.callTool`
McpAppsCallTool = "mcpApps.callTool", Unary, McpAppCallToolInput => McpAppCallToolResult, McpAppRequestError;
/// `mcpApps.toolInfo`
McpAppsToolInfo = "mcpApps.toolInfo", Unary, McpAppToolInfoInput => McpAppToolInfo, McpAppRequestError;
/// `mcpApps.readResource`
McpAppsReadResource = "mcpApps.readResource", Unary, McpAppReadResourceInput => McpAppReadResourceResult, McpAppRequestError;
/// `mcpApps.updateModelContext`
McpAppsUpdateModelContext = "mcpApps.updateModelContext", Unary, McpAppUpdateModelContextInput => (), McpAppRequestError;
/// `provider.uploadFeedback`
ProviderUploadFeedback = "provider.uploadFeedback", Unary, ProviderUploadFeedbackInput => ProviderUploadFeedbackResult, ProviderUploadFeedbackError;
/// `provider.mcpSignIn.start`
ProviderMcpSignInStart = "provider.mcpSignIn.start", Unary, ProviderMcpSignInStartInput => ProviderMcpSignInStartResult, ProviderMcpSignInError;
/// `provider.mcpSignIn.complete`
ProviderMcpSignInComplete = "provider.mcpSignIn.complete", Unary, ProviderMcpSignInCompleteInput => ProviderMcpSignInCompleteResult, ProviderMcpSignInError;
/// `mcpGateway.servers`
McpGatewayServers = "mcpGateway.servers", Unary, McpGatewayServersInput => McpGatewayServers, ServerSettingsError;
/// `mcpGateway.serverIcons`
McpServerIcons = "mcpGateway.serverIcons", Unary, Empty => McpServerIcons, ServerSettingsError;
/// `mcpGateway.signIn.start`
McpGatewaySignInStart = "mcpGateway.signIn.start", Unary, McpGatewayServerInput => McpGatewaySignInStartResult, ProviderMcpSignInError;
/// `mcpGateway.signIn.complete`
McpGatewaySignInComplete = "mcpGateway.signIn.complete", Unary, McpGatewaySignInCompleteInput => ProviderMcpSignInCompleteResult, ProviderMcpSignInError;
/// `mcpGateway.signOut`
McpGatewaySignOut = "mcpGateway.signOut", Unary, McpGatewaySignOutInput => (), ProviderMcpSignInError;
/// `subscribeVcsStatus`
SubscribeVcsStatus = "subscribeVcsStatus", Stream, VcsStatusSubscriptionInput => VcsStatusStreamEvent, SubscribeVcsStatusError;
/// `subscribeVcsBranch`
SubscribeVcsBranch = "subscribeVcsBranch", Stream, VcsStatusInput => VcsBranchStatus, SubscribeVcsStatusError;
/// `vcs.refreshBranch`
VcsRefreshBranch = "vcs.refreshBranch", Unary, VcsStatusInput => (), SubscribeVcsStatusError;
/// `subscribeWorktreeSetup`
SubscribeWorktreeSetup = "subscribeWorktreeSetup", Stream, WorktreeSetupSubscribeInput => Option<WorktreeSetupSnapshot>, Never;
/// `worktreeSetup.cancel`
WorktreeSetupCancel = "worktreeSetup.cancel", Unary, WorktreeSetupCancelInput => WorktreeSetupCancelResult, Never;
/// `vcs.pull`
VcsPull = "vcs.pull", Unary, VcsPullInput => VcsPullResult, GitCommandError;
/// `vcs.refreshStatus`
VcsRefreshStatus = "vcs.refreshStatus", Unary, VcsRefreshStatusInput => VcsRefreshStatusResponse, SubscribeVcsStatusError;
/// `git.runStackedAction`
GitRunStackedAction = "git.runStackedAction", Stream, GitRunStackedActionInput => GitActionProgressEvent, SubscribeVcsStatusError;
/// `git.resolvePullRequest`
GitResolvePullRequest = "git.resolvePullRequest", Unary, GitPullRequestRefInput => GitResolvePullRequestResult, SubscribeVcsStatusError;
/// `git.preparePullRequestThread`
GitPreparePullRequestThread = "git.preparePullRequestThread", Unary, GitPreparePullRequestThreadInput => GitPreparePullRequestThreadResult, SubscribeVcsStatusError;
/// `vcs.listRefs`
VcsListRefs = "vcs.listRefs", Unary, VcsListRefsInput => VcsListRefsResult, GitCommandError;
/// `vcs.createWorktree`
VcsCreateWorktree = "vcs.createWorktree", Unary, VcsCreateWorktreeInput2 => VcsCreateWorktreeResult, GitCommandError;
/// `vcs.removeWorktree`
VcsRemoveWorktree = "vcs.removeWorktree", Unary, VcsRemoveWorktreeInput => (), GitCommandError;
/// `vcs.createRef`
VcsCreateRef = "vcs.createRef", Unary, VcsCreateRefInput => VcsCreateRefResult, GitCommandError;
/// `vcs.switchRef`
VcsSwitchRef = "vcs.switchRef", Unary, VcsSwitchRefInput => VcsSwitchRefResult, GitCommandError;
/// `vcs.init`
VcsInit = "vcs.init", Unary, VcsInitInput => (), VcsInitError;
/// `review.getBranchCommits`
ReviewGetBranchCommits = "review.getBranchCommits", Unary, ReviewBranchCommitsInput => ReviewBranchCommitsResult, ReviewGetBranchCommitsError;
/// `review.getDiffPreview`
ReviewGetDiffPreview = "review.getDiffPreview", Unary, ReviewDiffPreviewInput => ReviewDiffPreviewResult, ReviewGetBranchCommitsError;
/// `review.getDiffFileContents`
ReviewGetDiffFileContents = "review.getDiffFileContents", Unary, ReviewDiffFileContentsInput => ReviewDiffFileContentsResult, ReviewGetBranchCommitsError;
/// `terminal.open`
TerminalOpen = "terminal.open", Unary, TerminalOpenInput => TerminalSessionSnapshot, TerminalOpenError;
/// `terminal.attach`
TerminalAttach = "terminal.attach", Stream, TerminalAttachInput => TerminalAttachStreamEvent, TerminalOpenError;
/// `terminal.observe`
TerminalObserve = "terminal.observe", Stream, TerminalObserveInput => TerminalAttachStreamEvent, TerminalOpenError;
/// `terminal.write`
TerminalWrite = "terminal.write", Unary, TerminalWriteInput => (), TerminalOpenError;
/// `terminal.resize`
TerminalResize = "terminal.resize", Unary, TerminalResizeInput => (), TerminalOpenError;
/// `terminal.clear`
TerminalClear = "terminal.clear", Unary, TerminalClearInput => (), TerminalOpenError;
/// `terminal.close`
TerminalClose = "terminal.close", Unary, TerminalCloseInput => (), TerminalOpenError;
/// `subscribeTerminalMetadata`
SubscribeTerminalMetadata = "subscribeTerminalMetadata", Stream, Empty => TerminalMetadataStreamEvent, Never;
/// `preview.open`
PreviewOpen = "preview.open", Unary, PreviewOpenInput => PreviewSessionSnapshot, PreviewOpenError;
/// `preview.resize`
PreviewResize = "preview.resize", Unary, PreviewResizeInput => PreviewSessionSnapshot, PreviewOpenError;
/// `preview.adjust`
PreviewAdjust = "preview.adjust", Unary, PreviewAdjustInput => PreviewSessionSnapshot, PreviewOpenError;
/// `preview.close`
PreviewClose = "preview.close", Unary, PreviewCloseInput => (), PreviewOpenError;
/// `preview.list`
PreviewList = "preview.list", Unary, PreviewListInput => PreviewListResult, Never;
/// `preview.clearProfile`
PreviewClearProfile = "preview.clearProfile", Unary, PreviewClearProfileInput => (), PreviewClearProfileError;
/// `preview.reportProfiles`
PreviewReportProfiles = "preview.reportProfiles", Unary, PreviewReportProfilesInput => (), Never;
/// `preview.reportStatus`
PreviewReportStatus = "preview.reportStatus", Unary, PreviewReportStatusInput => (), PreviewOpenError;
/// `subscribePreviewEvents`
SubscribePreviewEvents = "subscribePreviewEvents", Stream, Empty => PreviewEvent, Never;
/// `subscribeHtmlPreviewTheme`
SubscribeHtmlPreviewTheme = "subscribeHtmlPreviewTheme", Stream, SubscribeHtmlPreviewThemeInput => lit::True, Never;
/// `preview.stopLocalServer`
PreviewStopLocalServer = "preview.stopLocalServer", Unary, PreviewStopLocalServerInput => (), PreviewStopLocalServerError;
/// `subscribeDiscoveredLocalServers`
SubscribeDiscoveredLocalServers = "subscribeDiscoveredLocalServers", Stream, SubscribeDiscoveredLocalServersInput => DiscoveredLocalServerList, Never;
/// `device.configure`
DeviceConfigure = "device.configure", Unary, DeviceConfigureInput => DeviceServiceState, DeviceConfigureError;
/// `device.list`
DeviceList = "device.list", Unary, DeviceListInput => DeviceServiceState, DeviceConfigureError;
/// `device.testHost`
DeviceTestHost = "device.testHost", Unary, SshDeviceHostConfig => DeviceHostSummary, DeviceConfigureError;
/// `device.easAccount`
DeviceEasAccount = "device.easAccount", Unary, DeviceEasAccountInput => DeviceEasAccount, DeviceEasAccountError;
/// `device.simlockIdentity`
DeviceSimlockIdentity = "device.simlockIdentity", Unary, DeviceSimlockIdentityInput => DeviceSimlockIdentity, DeviceSimlockIdentityError;
/// `device.open`
DeviceOpen = "device.open", Unary, DeviceOpenInput => DeviceSession, DeviceConfigureError;
/// `device.close`
DeviceClose = "device.close", Unary, DeviceCloseInput => (), DeviceConfigureError;
/// `device.shutdown`
DeviceShutdown = "device.shutdown", Unary, DeviceShutdownInput => (), DeviceConfigureError;
/// `device.detail`
DeviceDetail = "device.detail", Unary, DeviceDetailInput => DeviceDetail, DeviceConfigureError;
/// `device.action`
DeviceAction = "device.action", Unary, DeviceActionInput => DeviceDetail, DeviceConfigureError;
/// `subscribeDeviceState`
SubscribeDeviceState = "subscribeDeviceState", Stream, Empty => DeviceServiceState, Never;
/// `subscribeServerConfig`
SubscribeServerConfig = "subscribeServerConfig", Stream, SubscribeServerConfigInput => ServerConfigStreamEvent, ServerGetConfigError;
/// `subscribeServerLifecycle`
SubscribeServerLifecycle = "subscribeServerLifecycle", Stream, Empty => ServerLifecycleStreamEvent, Never;
/// `subscribeResourceTelemetry`
SubscribeResourceTelemetry = "subscribeResourceTelemetry", Stream, Empty => ResourceTelemetrySnapshot, Never;
/// `orchestration.dispatchCommand`
DispatchCommand = "orchestration.dispatchCommand", Unary, OrchestrationV2Command => OrchestrationV2DispatchCommandResult, OrchestrationV2DispatchCommandError;
/// `orchestration.getWorkflowScript`
GetWorkflowScript = "orchestration.getWorkflowScript", Unary, OrchestrationV2GetWorkflowScriptInput => OrchestrationV2GetWorkflowScriptResult, OrchestrationGetWorkflowScriptError;
/// `orchestration.getNativeChildWork`
GetNativeChildWork = "orchestration.getNativeChildWork", Unary, OrchestrationV2GetNativeChildWorkInput => OrchestrationV2GetNativeChildWorkResult, OrchestrationV2GetNativeChildWorkError;
/// `orchestration.stopWorkflow`
StopWorkflow = "orchestration.stopWorkflow", Unary, OrchestrationV2StopWorkflowInput => (), OrchestrationV2StopWorkflowError;
/// `orchestration.forceStopThread`
ForceStopThread = "orchestration.forceStopThread", Unary, OrchestrationV2ForceStopThreadInput => OrchestrationV2ForceStopThreadResult, OrchestrationV2ForceStopThreadError;
/// `orchestration.getTurnItem`
GetTurnItem = "orchestration.getTurnItem", Unary, OrchestrationV2GetTurnItemInput => OrchestrationV2GetTurnItemResult, OrchestrationV2GetThreadProjectionError;
/// `orchestration.getTurnDiff`
GetTurnDiff = "orchestration.getTurnDiff", Unary, OrchestrationGetTurnDiffInput => OrchestrationGetFullThreadDiffResult, OrchestrationGetTurnDiffError;
/// `orchestration.getFullThreadDiff`
GetFullThreadDiff = "orchestration.getFullThreadDiff", Unary, OrchestrationGetFullThreadDiffInput => OrchestrationGetFullThreadDiffResult, OrchestrationGetFullThreadDiffError;
/// `orchestration.searchThreads`
SearchThreads = "orchestration.searchThreads", Unary, OrchestrationV2SearchThreadsInput => OrchestrationV2SearchThreadsResult, OrchestrationSearchThreadsError;
/// `orchestration.searchThread`
SearchThread = "orchestration.searchThread", Unary, OrchestrationV2SearchThreadInput => OrchestrationV2SearchThreadResult, OrchestrationV2SearchThreadError;
/// `orchestration.searchThreadStream`
SearchThreadStream = "orchestration.searchThreadStream", Stream, OrchestrationV2SearchThreadInput => OrchestrationV2SearchThreadResult, OrchestrationV2SearchThreadError;
/// `orchestration.getArchivedShellSnapshot`
GetArchivedShellSnapshot = "orchestration.getArchivedShellSnapshot", Unary, OrchestrationV2GetArchivedShellSnapshotInput => OrchestrationV2ArchivedShellSnapshot, OrchestrationV2GetShellSnapshotError;
/// `orchestration.getThreadFamily`
GetThreadFamily = "orchestration.getThreadFamily", Unary, OrchestrationV2GetThreadFamilyInput => OrchestrationV2ThreadFamily, OrchestrationV2GetShellSnapshotError;
/// `orchestration.getThreadTitles`
GetThreadTitles = "orchestration.getThreadTitles", Unary, OrchestrationV2GetThreadTitlesInput => IndexMap<ThreadId, String>, OrchestrationV2GetShellSnapshotError;
/// `orchestration.getThreadLinkMetadata`
GetThreadLinkMetadata = "orchestration.getThreadLinkMetadata", Unary, OrchestrationV2GetThreadTitlesInput => IndexMap<ThreadId, OrchestrationV2ThreadLinkMetadata>, OrchestrationV2GetShellSnapshotError;
/// `orchestration.getWorktreeThreadIds`
GetWorktreeThreadIds = "orchestration.getWorktreeThreadIds", Unary, OrchestrationV2GetWorktreeThreadIdsInput => OrchestrationV2WorktreeThreadIds, OrchestrationV2GetShellSnapshotError;
/// `orchestration.getOlderSettledThreads`
GetOlderSettledThreads = "orchestration.getOlderSettledThreads", Unary, OrchestrationV2GetOlderSettledThreadsInput => OrchestrationV2OlderSettledThreadsPage, OrchestrationV2GetShellSnapshotError;
/// `orchestration.getThreadProjection`
GetThreadProjection = "orchestration.getThreadProjection", Unary, OrchestrationV2GetThreadProjectionInput => OrchestrationV2ThreadProjection, OrchestrationV2GetThreadProjectionError;
/// `orchestration.launchThread`
LaunchThread = "orchestration.launchThread", Unary, OrchestrationV2ThreadLaunchInput => OrchestrationV2ThreadLaunchResult, OrchestrationV2ThreadLaunchError;
/// `orchestration.subscribeShell`
SubscribeShell = "orchestration.subscribeShell", Stream, OrchestrationV2SubscribeShellInput => OrchestrationV2ShellStreamItem, OrchestrationV2GetShellSnapshotError;
/// `orchestration.subscribeThread`
SubscribeThread = "orchestration.subscribeThread", Stream, OrchestrationV2SubscribeThreadInput => OrchestrationV2ThreadStreamItem, OrchestrationV2GetThreadProjectionError;
/// `orchestration.subscribeCommandOutput`
SubscribeCommandOutput = "orchestration.subscribeCommandOutput", Stream, OrchestrationV2SubscribeCommandOutputInput => OrchestrationV2CommandOutputFrame, OrchestrationV2CommandOutputError;
/// `orchestration.subscribePromptSuggestion`
SubscribePromptSuggestion = "orchestration.subscribePromptSuggestion", Stream, OrchestrationV2SubscribePromptSuggestionInput => Option<OrchestrationV2PromptSuggestion>, Never;
}
