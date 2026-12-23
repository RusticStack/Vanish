//! Every RPC method with its types and the scope a caller needs.

use crate::*;
use indexmap::IndexMap;

rpc_methods! {
/// `issues.list`
IssuesList = "issues.list", Unary, OrchestrationRead, IssueListInput => IssueListResult, IssuesListError;
/// `issues.summaries`
IssuesSummaries = "issues.summaries", Unary, OrchestrationRead, IssueSummariesInput => Vec<IssueSummary>, IssuesListError;
/// `issues.detail`
IssuesDetail = "issues.detail", Unary, OrchestrationRead, IssueDetailInput => IssueDetail, IssuesListError;
/// `issues.comments`
IssuesComments = "issues.comments", Unary, OrchestrationRead, IssueCommentsPageInput => IssueCommentsPage, IssuesListError;
/// `issues.templates`
IssuesTemplates = "issues.templates", Unary, OrchestrationRead, IssueScopeRef => IssueTemplateList, IssuesListError;
/// `issues.candidates`
IssuesCandidates = "issues.candidates", Unary, OrchestrationRead, IssueCandidatesInput => IssueCandidates, IssuesListError;
/// `issues.linkedThreads`
IssuesLinkedThreads = "issues.linkedThreads", Unary, OrchestrationRead, ThreadIssueKey => IssueLinkedThreadsResult, IssuesListError;
/// `issues.create`
IssuesCreate = "issues.create", Unary, SourceControlWrite, IssueCreateInput => IssueCreateResult, IssuesListError;
/// `issues.comment`
IssuesComment = "issues.comment", Unary, SourceControlWrite, IssueCommentInput => (), IssuesListError;
/// `issues.update`
IssuesUpdate = "issues.update", Unary, SourceControlWrite, IssueUpdateInput => (), IssuesListError;
/// `issues.setState`
IssuesSetState = "issues.setState", Unary, SourceControlWrite, IssueSetStateInput => (), IssuesListError;
/// `issues.react`
IssuesReact = "issues.react", Unary, SourceControlWrite, IssueReactionInput => (), IssuesListError;
/// `server.probe`
ServerProbe = "server.probe", Unary, OrchestrationRead, Empty => ServerProbeOutput, EnvironmentAuthorizationError;
/// `server.getConfig`
ServerGetConfig = "server.getConfig", Unary, OrchestrationRead, Empty => ServerConfig, ServerGetConfigError;
/// `server.refreshProviders`
ServerRefreshProviders = "server.refreshProviders", Unary, OrchestrationRead, ServerRefreshProvidersInput => ServerProviderUpdatedPayload, ServerRefreshProvidersError;
/// `tools.list`
ToolsList = "tools.list", Unary, OrchestrationRead, AgentToolsListInput => AgentToolsList, ToolsListError;
/// `tools.agentMcpServers`
ToolsAgentMcpServers = "tools.agentMcpServers", Unary, ProvidersManage, Empty => AgentMcpServers, EnvironmentAuthorizationError;
/// `server.updateProvider`
ServerUpdateProvider = "server.updateProvider", Unary, ProvidersManage, ServerProviderUpdateInput => ServerProviderUpdatedPayload, ServerUpdateProviderError;
/// `provider.consumeResetCredit`
ProviderConsumeResetCredit = "provider.consumeResetCredit", Unary, ProvidersManage, ProviderConsumeResetCreditInput => ProviderConsumeResetCreditResult, ServerRefreshProvidersError;
/// `provider.auth.start`
ProviderAuthStart = "provider.auth.start", Unary, ProvidersManage, ProviderAuthStartInput => ProviderAuthState, ServerRefreshProvidersError;
/// `provider.auth.complete`
ProviderAuthComplete = "provider.auth.complete", Unary, ProvidersManage, ProviderAuthCompleteInput => ProviderAuthState, ServerRefreshProvidersError;
/// `provider.chatgpt.reconnect-profile`
ChatGptReconnectProfile = "provider.chatgpt.reconnect-profile", Unary, ProvidersManage, ChatGptReconnectProfileInput => Option<ChatGptReconnectProfile>, ServerRefreshProvidersError;
/// `provider.chatgpt.import-profile`
ChatGptImportProfile = "provider.chatgpt.import-profile", Unary, ProvidersManage, ChatGptImportProfileInput => ProviderAuthState, ServerRefreshProvidersError;
/// `provider.chatgpt.handoff.subscribe`
ChatGptHandoffSubscribe = "provider.chatgpt.handoff.subscribe", Stream, ProvidersManage, ChatGptHandoffInput => ChatGptHandoffState, ServerRefreshProvidersError;
/// `provider.auth.respond`
ProviderAuthRespond = "provider.auth.respond", Unary, ProvidersManage, ProviderAuthRespondInput => ProviderAuthState, ServerRefreshProvidersError;
/// `provider.auth.cancel`
ProviderAuthCancel = "provider.auth.cancel", Unary, ProvidersManage, ProviderAuthCancelInput => ProviderAuthState, ServerRefreshProvidersError;
/// `provider.auth.removeMethod`
ProviderAuthRemoveMethod = "provider.auth.removeMethod", Unary, ProvidersManage, ProviderAuthRemoveMethodInput => ProviderAuthState, ServerRefreshProvidersError;
/// `provider.auth.logout`
ProviderAuthLogout = "provider.auth.logout", Unary, ProvidersManage, ProviderSetupInput => ProviderAuthState, ServerRefreshProvidersError;
/// `provider.auth.subscribe`
ProviderAuthSubscribe = "provider.auth.subscribe", Stream, ProvidersManage, ProviderSetupInput => ProviderAuthState, ServerRefreshProvidersError;
/// `provider.install.start`
ProviderInstallStart = "provider.install.start", Unary, ProvidersManage, ProviderSetupInput => ProviderInstallState, ServerRefreshProvidersError;
/// `provider.install.cancel`
ProviderInstallCancel = "provider.install.cancel", Unary, ProvidersManage, ProviderInstallCancelInput => ProviderInstallState, ServerRefreshProvidersError;
/// `provider.install.subscribe`
ProviderInstallSubscribe = "provider.install.subscribe", Stream, OrchestrationRead, ProviderSetupInput => ProviderInstallState, ServerRefreshProvidersError;
/// `provider.install.remove`
ProviderInstallRemove = "provider.install.remove", Unary, ProvidersManage, ProviderSetupInput => ProviderInstallState, ServerRefreshProvidersError;
/// `server.updateServer`
ServerUpdateServer = "server.updateServer", Unary, EnvironmentMaintain, ServerSelfUpdateInput => ServerSelfUpdateResult, ServerUpdateServerError;
/// `server.getNpmRelease`
ServerGetNpmRelease = "server.getNpmRelease", Unary, OrchestrationRead, ServerNpmReleaseInput => Option<ServerNpmRelease>, ServerGetNpmReleaseError;
/// `server.updateServerWithProgress`
ServerUpdateServerWithProgress = "server.updateServerWithProgress", Stream, EnvironmentMaintain, ServerSelfUpdateInput => ServerSelfUpdateProgressEvent, ServerUpdateServerError;
/// `server.commitDesktopUpdate`
ServerCommitDesktopUpdate = "server.commitDesktopUpdate", Unary, EnvironmentMaintain, DesktopUpdateCommitInput => ServerSelfUpdateResult, ServerUpdateServerError;
/// `server.upsertKeybinding`
ServerUpsertKeybinding = "server.upsertKeybinding", Unary, SettingsWrite, ServerUpsertKeybindingInput => ServerRemoveKeybindingResult, ServerUpsertKeybindingError;
/// `server.removeKeybinding`
ServerRemoveKeybinding = "server.removeKeybinding", Unary, SettingsWrite, ServerRemoveKeybindingInput => ServerRemoveKeybindingResult, ServerUpsertKeybindingError;
/// `server.runStorageCleanup`
ServerRunStorageCleanup = "server.runStorageCleanup", Unary, SettingsWrite, Empty => StorageCleanupReport, ServerRunStorageCleanupError;
/// `server.getStorageCleanupReport`
ServerGetStorageCleanupReport = "server.getStorageCleanupReport", Stream, OrchestrationRead, Empty => Option<StorageCleanupReport>, EnvironmentAuthorizationError;
/// `server.getDatabaseStorage`
ServerGetDatabaseStorage = "server.getDatabaseStorage", Stream, OrchestrationRead, Empty => Option<DatabaseStorageStatus>, EnvironmentAuthorizationError;
/// `server.getSettings`
ServerGetSettings = "server.getSettings", Unary, OrchestrationRead, Empty => ServerSettings, ServerRunStorageCleanupError;
/// `server.reclaimDatabaseSpace`
ServerReclaimDatabaseSpace = "server.reclaimDatabaseSpace", Unary, EnvironmentMaintain, Empty => (), ServerReclaimDatabaseSpaceError;
/// `server.updateSettings`
ServerUpdateSettings = "server.updateSettings", Unary, SettingsWrite, ServerUpdateSettingsInput => ServerSettingsUpdateResult, ServerRunStorageCleanupError;
/// `peerLinks.list`
PeerLinksList = "peerLinks.list", Unary, AccessRead, Empty => PeerLinksListOutput, PeerLinksListError;
/// `peerLinks.names`
PeerLinksNames = "peerLinks.names", Unary, OrchestrationRead, Empty => PeerLinksNamesOutput, PeerLinksListError;
/// `threadHandoff.options`
ThreadHandoffOptions = "threadHandoff.options", Unary, OrchestrationRead, ThreadHandoffOptionsInput => ThreadHandoffOptionsOutput, ThreadHandoffOptionsError;
/// `threadHandoff.start`
ThreadHandoffStart = "threadHandoff.start", Unary, OrchestrationOperate, ThreadHandoffStartInput => OrchestrationV2ThreadHandoff, ThreadHandoffOptionsError;
/// `threadHandoff.cancel`
ThreadHandoffCancel = "threadHandoff.cancel", Unary, OrchestrationOperate, ThreadHandoffCancelInput => Empty, ThreadHandoffOptionsError;
/// `threadHandoff.adopt`
ThreadHandoffAdopt = "threadHandoff.adopt", Unary, OrchestrationOperate, ThreadHandoffAdoptInput => Empty, ThreadHandoffOptionsError;
/// `peerLinks.link`
PeerLinksLink = "peerLinks.link", Unary, AccessWrite, PeerLinkCreateInput => PeerLink, PeerLinksListError;
/// `peerLinks.unlink`
PeerLinksUnlink = "peerLinks.unlink", Unary, AccessWrite, PeerLinkRemoveInput => PeerLinkRemoveResult, PeerLinksListError;
/// `peerLinks.answerRequest`
PeerLinksAnswerRequest = "peerLinks.answerRequest", Unary, AccessWrite, PeerLinkRequestAnswerInput => (), PeerLinksAnswerRequestError;
/// `peerLinks.subscribeThread`
PeerLinksSubscribeThread = "peerLinks.subscribeThread", Stream, OrchestrationRead, PeerLinkSubscribeThreadInput => OrchestrationV2ThreadStreamItem, PeerLinksSubscribeThreadError;
/// `peerLinks.threadHistoryPage`
PeerLinksThreadHistoryPage = "peerLinks.threadHistoryPage", Unary, OrchestrationRead, PeerLinkThreadHistoryInput => OrchestrationV2ThreadHistoryPage, PeerLinksSubscribeThreadError;
/// `peerLinks.threadItem`
PeerLinksThreadItem = "peerLinks.threadItem", Unary, OrchestrationRead, PeerLinkThreadItemInput => OrchestrationV2GetTurnItemResult, PeerLinksSubscribeThreadError;
/// `peerLinks.pairClient`
PeerLinksPairClient = "peerLinks.pairClient", Unary, AccessWrite, PeerLinkClientPairingInput => PeerLinkClientPairingResult, PeerLinksListError;
/// `peerLinks.pairLink`
PeerLinksPairLink = "peerLinks.pairLink", Unary, AccessWrite, PeerLinkLinkPairingInput => PeerLinkClientPairingResult, PeerLinksListError;
/// `server.discoverSourceControl`
ServerDiscoverSourceControl = "server.discoverSourceControl", Unary, OrchestrationRead, Empty => SourceControlDiscoveryResult, EnvironmentAuthorizationError;
/// `server.checkSecretSource`
ServerCheckSecretSource = "server.checkSecretSource", Unary, SettingsWrite, ServerCheckSecretSourceInput => SecretSourceCheckResult, EnvironmentAuthorizationError;
/// `server.getProviderRuntimeModeLimits`
ServerGetProviderRuntimeModeLimits = "server.getProviderRuntimeModeLimits", Unary, OrchestrationRead, ProviderRuntimeModeLimitsInput => ProviderRuntimeModeLimitsResult, EnvironmentAuthorizationError;
/// `server.getTraceDiagnostics`
ServerGetTraceDiagnostics = "server.getTraceDiagnostics", Unary, DiagnosticsRead, Empty => ServerTraceDiagnosticsResult, EnvironmentAuthorizationError;
/// `server.getProcessDiagnostics`
ServerGetProcessDiagnostics = "server.getProcessDiagnostics", Unary, DiagnosticsRead, Empty => ServerProcessDiagnosticsResult, EnvironmentAuthorizationError;
/// `server.getHostResources`
ServerGetHostResources = "server.getHostResources", Unary, OrchestrationRead, Empty => HostResourcesSnapshot, EnvironmentAuthorizationError;
/// `server.getProcessResourceHistory`
ServerGetProcessResourceHistory = "server.getProcessResourceHistory", Unary, DiagnosticsRead, ServerProcessResourceHistoryInput => ServerProcessResourceHistoryResult, EnvironmentAuthorizationError;
/// `server.getResourceTelemetryHistory`
ServerGetResourceTelemetryHistory = "server.getResourceTelemetryHistory", Unary, DiagnosticsRead, ResourceTelemetryHistoryInput => ResourceTelemetryHistory, EnvironmentAuthorizationError;
/// `server.retryResourceTelemetry`
ServerRetryResourceTelemetry = "server.retryResourceTelemetry", Unary, DiagnosticsRead, Empty => ResourceTelemetryRetryResult, EnvironmentAuthorizationError;
/// `server.checkOtlpEndpoint`
ServerCheckOtlpEndpoint = "server.checkOtlpEndpoint", Unary, SettingsWrite, OtlpEndpointCheckInput => OtlpEndpointCheckResult, EnvironmentAuthorizationError;
/// `server.listTextGeneratorModels`
ServerListTextGeneratorModels = "server.listTextGeneratorModels", Unary, SettingsWrite, ListTextGeneratorModelsInput => ListTextGeneratorModelsResult, ServerListTextGeneratorModelsError;
/// `server.prepareTriage`
ServerPrepareTriage = "server.prepareTriage", Unary, OrchestrationOperate, ServerPrepareTriageInput => ServerPrepareTriageResult, ServerPrepareTriageError2;
/// `server.getUsageSummary`
ServerGetUsageSummary = "server.getUsageSummary", Unary, DiagnosticsRead, UsageSummaryInput => UsageSummary, ServerGetUsageSummaryError;
/// `server.refreshUsageRates`
ServerRefreshUsageRates = "server.refreshUsageRates", Unary, DiagnosticsRead, Empty => UsagePricing, EnvironmentAuthorizationError;
/// `server.signalProcess`
ServerSignalProcess = "server.signalProcess", Unary, EnvironmentMaintain, ServerSignalProcessInput => ServerSignalProcessResult, EnvironmentAuthorizationError;
/// `workflows.subscribe`
WorkflowsSubscribe = "workflows.subscribe", Stream, OrchestrationRead, WorkflowRunsSubscribeInput => WorkflowRunsUpdate, EnvironmentAuthorizationError;
/// `workflows.counts`
WorkflowsCounts = "workflows.counts", Stream, OrchestrationRead, WorkflowRunsSubscribeInput => WorkflowCounts, EnvironmentAuthorizationError;
/// `workflows.get`
WorkflowsGet = "workflows.get", Unary, OrchestrationRead, WorkflowRunGetInput => WorkflowRunDetail, WorkflowsGetError;
/// `workflows.about`
WorkflowsAbout = "workflows.about", Unary, OrchestrationRead, WorkflowRunsAboutInput => WorkflowRunsAbout, WorkflowsGetError;
/// `workflows.answer`
WorkflowsAnswer = "workflows.answer", Unary, OrchestrationOperate, WorkflowAnswerInput => (), WorkflowsGetError;
/// `workflows.resume`
WorkflowsResume = "workflows.resume", Unary, OrchestrationOperate, WorkflowRunResumeInput => (), WorkflowsGetError;
/// `workflows.cancel`
WorkflowsCancel = "workflows.cancel", Unary, OrchestrationOperate, WorkflowRunCancelInput => (), WorkflowsGetError;
/// `workflows.getDefinition`
WorkflowsGetDefinition = "workflows.getDefinition", Unary, FilesystemRead, Empty => WorkflowDefinitionFiles, EnvironmentAuthorizationError;
/// `workflows.saveDefinition`
WorkflowsSaveDefinition = "workflows.saveDefinition", Unary, TerminalOperate, WorkflowDefinitionSaveInput => WorkflowDefinitionChangeResult, EnvironmentAuthorizationError;
/// `workflows.deleteDefinition`
WorkflowsDeleteDefinition = "workflows.deleteDefinition", Unary, TerminalOperate, WorkflowDefinitionDeleteInput => WorkflowDefinitionChangeResult, EnvironmentAuthorizationError;
/// `scheduledTasks.subscribe`
ScheduledTasksSubscribe = "scheduledTasks.subscribe", Stream, OrchestrationRead, Empty => ScheduledTaskListResult, ScheduledTasksSubscribeError;
/// `scheduledTasks.upsert`
ScheduledTasksUpsert = "scheduledTasks.upsert", Unary, OrchestrationOperate, ScheduledTaskUpsertInput => ScheduledTaskMutationResult, ScheduledTasksSubscribeError;
/// `scheduledTasks.setEnabled`
ScheduledTasksSetEnabled = "scheduledTasks.setEnabled", Unary, OrchestrationOperate, ScheduledTaskSetEnabledInput => ScheduledTaskMutationResult, ScheduledTasksSubscribeError;
/// `scheduledTasks.delete`
ScheduledTasksDelete = "scheduledTasks.delete", Unary, OrchestrationOperate, ScheduledTaskDeleteInput => ScheduledTaskDeleteResult, ScheduledTasksSubscribeError;
/// `scheduledTasks.runNow`
ScheduledTasksRunNow = "scheduledTasks.runNow", Unary, OrchestrationOperate, ScheduledTaskRunNowInput => ScheduledTaskRunNowResult, ScheduledTasksSubscribeError;
/// `scheduledTasks.rotateWebhookToken`
ScheduledTasksRotateWebhookToken = "scheduledTasks.rotateWebhookToken", Unary, OrchestrationOperate, ScheduledTaskRotateWebhookTokenInput => ScheduledTaskMutationResult, ScheduledTasksSubscribeError;
/// `secrets.answerRequest`
SecretsAnswerRequest = "secrets.answerRequest", Unary, OrchestrationOperate, SecretRequestAnswerInput => (), SecretsAnswerRequestError;
/// `secrets.storePasted`
SecretsStorePasted = "secrets.storePasted", Unary, OrchestrationOperate, SecretStorePastedInput => SecretStorePastedResult, SecretsAnswerRequestError;
/// `scheduledTasks.listWebhookDeliveries`
ScheduledTasksListWebhookDeliveries = "scheduledTasks.listWebhookDeliveries", Unary, OrchestrationOperate, ScheduledTaskListWebhookDeliveriesInput => ScheduledTaskListWebhookDeliveriesResult, ScheduledTasksSubscribeError;
/// `scheduledTasks.getWebhookDelivery`
ScheduledTasksGetWebhookDelivery = "scheduledTasks.getWebhookDelivery", Unary, OrchestrationOperate, ScheduledTaskGetWebhookDeliveryInput => ScheduledTaskGetWebhookDeliveryResult, ScheduledTasksSubscribeError;
/// `server.reportClientActivity`
ServerReportClientActivity = "server.reportClientActivity", Unary, OrchestrationRead, ClientActivityReportInput => (), EnvironmentAuthorizationError;
/// `pullRequests.list`
PullRequestsList = "pullRequests.list", Unary, OrchestrationRead, PullRequestListInput => PullRequestListResult, PullRequestsListError;
/// `pullRequests.listStats`
PullRequestsListStats = "pullRequests.listStats", Unary, OrchestrationRead, PullRequestListStatsInput => PullRequestListStatsResult, PullRequestsListError;
/// `pullRequests.filterOptions`
PullRequestsFilterOptions = "pullRequests.filterOptions", Unary, OrchestrationRead, PullRequestFilterOptionsInput => PullRequestFilterOptions, PullRequestsListError;
/// `pullRequests.summary`
PullRequestsSummary = "pullRequests.summary", Unary, OrchestrationRead, PullRequestRef => PullRequestSummary, PullRequestsListError;
/// `pullRequests.routing`
PullRequestsRouting = "pullRequests.routing", Unary, OrchestrationRead, PullRequestRef => PullRequestRoutingResult, PullRequestsListError;
/// `pullRequests.routingIdentity`
PullRequestsRoutingIdentity = "pullRequests.routingIdentity", Unary, OrchestrationRead, PullRequestRoutingIdentityInput => PullRequestRoutingIdentityResult, PullRequestsListError;
/// `pullRequests.stack`
PullRequestsStack = "pullRequests.stack", Unary, OrchestrationRead, PullRequestRef => Option<PullRequestStack>, PullRequestsListError;
/// `pullRequests.linkedThreads`
PullRequestsLinkedThreads = "pullRequests.linkedThreads", Unary, OrchestrationRead, PullRequestRef => PullRequestLinkedThreadsResult, PullRequestsListError;
/// `pullRequests.detail`
PullRequestsDetail = "pullRequests.detail", Unary, OrchestrationRead, PullRequestRef => PullRequestDetail, PullRequestsListError;
/// `pullRequests.preview`
PullRequestsPreview = "pullRequests.preview", Unary, OrchestrationRead, PullRequestRef => PullRequestPreview, PullRequestsListError;
/// `pullRequests.checks`
PullRequestsChecks = "pullRequests.checks", Unary, OrchestrationRead, PullRequestRef => Option<PullRequestChecks>, PullRequestsListError;
/// `pullRequests.activity`
PullRequestsActivity = "pullRequests.activity", Unary, OrchestrationRead, PullRequestRef => PullRequestActivity, PullRequestsListError;
/// `pullRequests.artifacts`
PullRequestsArtifacts = "pullRequests.artifacts", Unary, OrchestrationRead, PullRequestArtifactsInput => PullRequestArtifacts, PullRequestsListError;
/// `pullRequests.reviewGuide`
PullRequestsReviewGuide = "pullRequests.reviewGuide", Unary, OrchestrationRead, PullRequestRef => PullRequestReviewGuideResult, PullRequestsListError;
/// `pullRequests.generateReviewGuide`
PullRequestsGenerateReviewGuide = "pullRequests.generateReviewGuide", Unary, OrchestrationOperate, PullRequestRef => PullRequestReviewGuideResult, PullRequestsListError;
/// `pullRequests.threadComments`
PullRequestsThreadComments = "pullRequests.threadComments", Unary, OrchestrationRead, PullRequestThreadCommentsInput => PullRequestThreadCommentsResult, PullRequestsListError;
/// `pullRequests.diffFileContents`
PullRequestsDiffFileContents = "pullRequests.diffFileContents", Unary, OrchestrationRead, PullRequestDiffFileContentsInput => PullRequestDiffFileContentsResult, PullRequestsListError;
/// `pullRequests.filesViewed`
PullRequestsFilesViewed = "pullRequests.filesViewed", Unary, OrchestrationRead, PullRequestRef => PullRequestFilesViewedResult, PullRequestsListError;
/// `pullRequests.changeBreakdown`
PullRequestsChangeBreakdown = "pullRequests.changeBreakdown", Unary, OrchestrationRead, PullRequestRef => Option<PullRequestChangeBreakdown>, PullRequestsListError;
/// `pullRequests.setFilesViewed`
PullRequestsSetFilesViewed = "pullRequests.setFilesViewed", Unary, SourceControlWrite, PullRequestSetFilesViewedInput => (), PullRequestsListError;
/// `pullRequests.runAction`
PullRequestsRunAction = "pullRequests.runAction", Unary, SourceControlWrite, PullRequestActionInput => PullRequestSummary, PullRequestsListError;
/// `pullRequests.update`
PullRequestsUpdate = "pullRequests.update", Unary, SourceControlWrite, PullRequestUpdateInput => (), PullRequestsListError;
/// `pullRequests.comment`
PullRequestsComment = "pullRequests.comment", Unary, SourceControlWrite, PullRequestCommentInput => (), PullRequestsListError;
/// `pullRequests.updateComment`
PullRequestsUpdateComment = "pullRequests.updateComment", Unary, SourceControlWrite, PullRequestCommentUpdateInput => (), PullRequestsListError;
/// `pullRequests.submitReview`
PullRequestsSubmitReview = "pullRequests.submitReview", Unary, SourceControlWrite, PullRequestSubmitReviewInput => (), PullRequestsListError;
/// `pullRequests.replyToThread`
PullRequestsReplyToThread = "pullRequests.replyToThread", Unary, SourceControlWrite, PullRequestThreadReplyInput => (), PullRequestsListError;
/// `pullRequests.setThreadResolution`
PullRequestsSetThreadResolution = "pullRequests.setThreadResolution", Unary, SourceControlWrite, PullRequestThreadResolutionInput => (), PullRequestsListError;
/// `pullRequests.setReaction`
PullRequestsSetReaction = "pullRequests.setReaction", Unary, SourceControlWrite, PullRequestReactionInput => (), PullRequestsListError;
/// `pullRequests.invalidate`
PullRequestsInvalidate = "pullRequests.invalidate", Unary, OrchestrationRead, PullRequestInvalidateInput => (), PullRequestsListError;
/// `pullRequests.reportState`
PullRequestsReportState = "pullRequests.reportState", Unary, OrchestrationRead, PullRequestReportStateInput => (), PullRequestsListError;
/// `pullRequests.subscribeRefreshes`
PullRequestsSubscribeRefreshes = "pullRequests.subscribeRefreshes", Stream, OrchestrationRead, PullRequestSubscribeRefreshesInput => PullRequestRefreshSignal, EnvironmentAuthorizationError;
/// `pullRequests.subscribeLinkedThreadRefreshes`
PullRequestsSubscribeLinkedThreadRefreshes = "pullRequests.subscribeLinkedThreadRefreshes", Stream, OrchestrationRead, Empty => u64, EnvironmentAuthorizationError;
/// `pullRequests.reviewerCandidates`
PullRequestsReviewerCandidates = "pullRequests.reviewerCandidates", Unary, OrchestrationRead, PullRequestReviewerCandidatesInput => PullRequestReviewerCandidateList, PullRequestsListError;
/// `pullRequests.requestReviewers`
PullRequestsRequestReviewers = "pullRequests.requestReviewers", Unary, SourceControlWrite, PullRequestReviewerRequestInput => (), PullRequestsListError;
/// `pullRequests.labelCandidates`
PullRequestsLabelCandidates = "pullRequests.labelCandidates", Unary, OrchestrationRead, PullRequestRef => PullRequestLabelCandidateList, PullRequestsListError;
/// `pullRequests.setLabels`
PullRequestsSetLabels = "pullRequests.setLabels", Unary, SourceControlWrite, PullRequestLabelChangeInput => (), PullRequestsListError;
/// `sourceControl.lookupRepository`
SourceControlLookupRepository = "sourceControl.lookupRepository", Unary, OrchestrationRead, SourceControlRepositoryLookupInput => SourceControlRepositoryInfo, SourceControlLookupRepositoryError;
/// `sourceControl.cloneRepository`
SourceControlCloneRepository = "sourceControl.cloneRepository", Unary, SourceControlWrite, SourceControlCloneRepositoryInput => SourceControlCloneRepositoryResult, SourceControlLookupRepositoryError;
/// `sourceControl.publishRepository`
SourceControlPublishRepository = "sourceControl.publishRepository", Unary, SourceControlWrite, SourceControlPublishRepositoryInput => SourceControlPublishRepositoryResult, SourceControlLookupRepositoryError;
/// `sourceControl.publishHost`
SourceControlPublishHost = "sourceControl.publishHost", Unary, OrchestrationRead, SourceControlPublishHostInput => SourceControlPublishHostResult, SourceControlLookupRepositoryError;
/// `sourceControl.signInStart`
SourceControlSignInStart = "sourceControl.signInStart", Unary, SettingsWrite, SourceControlSignInInput => SourceControlSignInPrompt, SourceControlSignInStartError;
/// `sourceControl.signInWait`
SourceControlSignInWait = "sourceControl.signInWait", Unary, SettingsWrite, SourceControlSignInInput => SourceControlSignInResult, SourceControlSignInStartError;
/// `sourceControl.signInCancel`
SourceControlSignInCancel = "sourceControl.signInCancel", Unary, SettingsWrite, SourceControlSignInInput => (), SourceControlSignInStartError;
/// `sourceControl.appAccess`
SourceControlAppAccess = "sourceControl.appAccess", Unary, OrchestrationRead, SourceControlAppAccessInput => SourceControlAppAccess, EnvironmentAuthorizationError;
/// `sourceControl.starred`
SourceControlStarred = "sourceControl.starred", Unary, OrchestrationRead, SourceControlStarredInput => bool, EnvironmentAuthorizationError;
/// `sourceControl.star`
SourceControlStar = "sourceControl.star", Unary, SourceControlWrite, SourceControlStarredInput => bool, EnvironmentAuthorizationError;
/// `projectClone.start`
ProjectCloneStart = "projectClone.start", Unary, SourceControlWrite, ProjectCloneStartInput => ProjectCloneStartResult, ProjectCloneStartError;
/// `projectClone.cancel`
ProjectCloneCancel = "projectClone.cancel", Unary, SourceControlWrite, ProjectCloneActionInput => ProjectCloneActionResult, EnvironmentAuthorizationError;
/// `projectClone.retry`
ProjectCloneRetry = "projectClone.retry", Unary, SourceControlWrite, ProjectCloneActionInput => ProjectCloneActionResult, SourceControlLookupRepositoryError;
/// `subscribeProjectClones`
SubscribeProjectClones = "subscribeProjectClones", Stream, OrchestrationRead, Empty => Vec<ProjectCloneSnapshot>, EnvironmentAuthorizationError;
/// `projects.listEntries`
ProjectsListEntries = "projects.listEntries", Unary, FilesystemRead, ProjectListEntriesInput => ProjectListEntriesResult, ProjectsListEntriesError;
/// `projects.listIgnoredFiles`
ProjectsListIgnoredFiles = "projects.listIgnoredFiles", Unary, FilesystemRead, ProjectListIgnoredFilesInput => ProjectListIgnoredFilesResult, ProjectsListEntriesError;
/// `projects.readFile`
ProjectsReadFile = "projects.readFile", Unary, FilesystemRead, ProjectReadFileInput => ProjectReadFileResult, ProjectsReadFileError;
/// `projects.searchContents`
ProjectsSearchContents = "projects.searchContents", Unary, FilesystemRead, ProjectSearchContentsInput => ProjectSearchContentsResult, ProjectsSearchContentsError;
/// `projects.searchEntries`
ProjectsSearchEntries = "projects.searchEntries", Unary, FilesystemRead, ProjectSearchEntriesInput => ProjectSearchEntriesResult, ProjectsSearchEntriesError;
/// `projects.ensureScratch`
ProjectsEnsureScratch = "projects.ensureScratch", Unary, OrchestrationOperate, Empty => ProjectEnsureScratchResult, ProjectsEnsureScratchError;
/// `projects.createNew`
ProjectsCreateNew = "projects.createNew", Unary, OrchestrationOperate, ProjectCreateNewInput => ProjectCreateNewResult, ProjectsEnsureScratchError;
/// `projects.createFromThread`
ProjectsCreateFromThread = "projects.createFromThread", Unary, OrchestrationOperate, ProjectCreateFromThreadInput => ProjectCreateFromThreadResult, ProjectsEnsureScratchError;
/// `threads.moveWorkspace`
ThreadsMoveWorkspace = "threads.moveWorkspace", Unary, OrchestrationOperate, ThreadsMoveWorkspaceInput => ThreadsMoveWorkspaceOutput, ProjectsEnsureScratchError;
/// `projects.writeFile`
ProjectsWriteFile = "projects.writeFile", Unary, FilesystemWrite, ProjectWriteFileInput => ProjectWriteFileResult, ProjectsWriteFileError;
/// `projects.mutate`
ProjectsMutate = "projects.mutate", Unary, OrchestrationOperate, ProjectMutation => Project, ProjectsMutateError;
/// `shell.openInEditor`
ShellOpenInEditor = "shell.openInEditor", Unary, OrchestrationOperate, LaunchEditorInput => (), ShellOpenInEditorError;
/// `filesystem.browse`
FilesystemBrowse = "filesystem.browse", Unary, FilesystemRead, FilesystemBrowseInput => FilesystemBrowseResult, FilesystemBrowseError2;
/// `workspace.listFolders`
WorkspaceListFolders = "workspace.listFolders", Unary, FilesystemRead, WorkspaceListFoldersInput => WorkspaceListFoldersResult, WorkspaceListFoldersError;
/// `workspace.scanFolders`
WorkspaceScanFolders = "workspace.scanFolders", Unary, FilesystemRead, WorkspaceScanFoldersInput => WorkspaceScanFoldersResult, WorkspaceListFoldersError;
/// `workspace.taskFolder`
WorkspaceTaskFolder = "workspace.taskFolder", Unary, FilesystemRead, WorkspaceTaskFolderInput => WorkspaceTaskFolderResult, WorkspaceTaskFolderError;
/// `workspace.addTaskFolderRepository`
WorkspaceAddTaskFolderRepository = "workspace.addTaskFolderRepository", Unary, SourceControlWrite, WorkspaceAddTaskFolderRepositoryInput => TaskFolder, WorkspaceTaskFolderError;
/// `workspace.layoutCommands`
WorkspaceLayoutCommands = "workspace.layoutCommands", Unary, FilesystemRead, WorkspaceLayoutCommandsInput => WorkspaceLayoutCommandsResult, WorkspaceTaskFolderError;
/// `workspace.approveLayoutCommands`
WorkspaceApproveLayoutCommands = "workspace.approveLayoutCommands", Unary, TerminalOperate, WorkspaceApproveLayoutCommandsInput => WorkspaceLayoutCommandsResult, WorkspaceTaskFolderError;
/// `filesystem.getMetadata`
FilesystemGetMetadata = "filesystem.getMetadata", Unary, FilesystemRead, FilesystemGetMetadataInput => FilesystemGetMetadataResult, EnvironmentAuthorizationError;
/// `agentSessions.scan`
AgentSessionsScan = "agentSessions.scan", Unary, OrchestrationRead, Empty => AgentSessionScanResult, AgentSessionsScanError;
/// `agentSessions.import`
AgentSessionsImport = "agentSessions.import", Unary, OrchestrationOperate, AgentSessionImportInput => AgentSessionImportResult, AgentSessionsImportError;
/// `assets.createUrl`
AssetsCreateUrl = "assets.createUrl", Unary, OrchestrationRead, AssetCreateUrlInput => AssetCreateUrlResult, AssetsCreateUrlError;
/// `assets.persistChatAttachments`
AssetsPersistChatAttachments = "assets.persistChatAttachments", Unary, OrchestrationOperate, PersistChatAttachmentsInput => PersistChatAttachmentsResult, AssetsPersistChatAttachmentsError;
/// `attachments.createUploadUrl`
AttachmentsCreateUploadUrl = "attachments.createUploadUrl", Unary, OrchestrationOperate, AttachmentCreateUploadUrlInput => AttachmentCreateUploadUrlResult, AttachmentsCreateUploadUrlError;
/// `attachments.delete`
AttachmentsDelete = "attachments.delete", Unary, OrchestrationOperate, AttachmentDeleteInput => (), EnvironmentAuthorizationError;
/// `mcpApps.callTool`
McpAppsCallTool = "mcpApps.callTool", Unary, OrchestrationOperate, McpAppCallToolInput => McpAppCallToolResult, McpAppsCallToolError;
/// `mcpApps.toolInfo`
McpAppsToolInfo = "mcpApps.toolInfo", Unary, OrchestrationRead, McpAppToolInfoInput => McpAppToolInfo, McpAppsCallToolError;
/// `mcpApps.readResource`
McpAppsReadResource = "mcpApps.readResource", Unary, OrchestrationRead, McpAppReadResourceInput => McpAppReadResourceResult, McpAppsCallToolError;
/// `mcpApps.updateModelContext`
McpAppsUpdateModelContext = "mcpApps.updateModelContext", Unary, OrchestrationOperate, McpAppUpdateModelContextInput => (), McpAppsCallToolError;
/// `provider.uploadFeedback`
ProviderUploadFeedback = "provider.uploadFeedback", Unary, OrchestrationOperate, ProviderUploadFeedbackInput => ProviderUploadFeedbackResult, ProviderUploadFeedbackError2;
/// `provider.mcpSignIn.start`
ProviderMcpSignInStart = "provider.mcpSignIn.start", Unary, ProvidersManage, ProviderMcpSignInStartInput => ProviderMcpSignInStartResult, ProviderMcpSignInStartError;
/// `provider.mcpSignIn.complete`
ProviderMcpSignInComplete = "provider.mcpSignIn.complete", Unary, ProvidersManage, ProviderMcpSignInCompleteInput => ProviderMcpSignInCompleteResult, ProviderMcpSignInStartError;
/// `mcpGateway.servers`
McpGatewayServers = "mcpGateway.servers", Unary, OrchestrationRead, McpGatewayServersInput => McpGatewayServers, ServerRunStorageCleanupError;
/// `mcpGateway.serverIcons`
McpServerIcons = "mcpGateway.serverIcons", Unary, OrchestrationRead, Empty => McpServerIcons, ServerRunStorageCleanupError;
/// `mcpGateway.signIn.start`
McpGatewaySignInStart = "mcpGateway.signIn.start", Unary, ProvidersManage, McpGatewayServerInput => McpGatewaySignInStartResult, ProviderMcpSignInStartError;
/// `mcpGateway.signIn.complete`
McpGatewaySignInComplete = "mcpGateway.signIn.complete", Unary, ProvidersManage, McpGatewaySignInCompleteInput => ProviderMcpSignInCompleteResult, ProviderMcpSignInStartError;
/// `mcpGateway.signOut`
McpGatewaySignOut = "mcpGateway.signOut", Unary, ProvidersManage, McpGatewaySignOutInput => (), ProviderMcpSignInStartError;
/// `subscribeVcsStatus`
SubscribeVcsStatus = "subscribeVcsStatus", Stream, OrchestrationRead, VcsStatusSubscriptionInput => VcsStatusStreamEvent, SubscribeVcsStatusError;
/// `subscribeVcsBranch`
SubscribeVcsBranch = "subscribeVcsBranch", Stream, OrchestrationRead, VcsStatusInput => VcsBranchStatus, SubscribeVcsStatusError;
/// `vcs.refreshBranch`
VcsRefreshBranch = "vcs.refreshBranch", Unary, OrchestrationRead, VcsStatusInput => (), SubscribeVcsStatusError;
/// `subscribeWorktreeSetup`
SubscribeWorktreeSetup = "subscribeWorktreeSetup", Stream, OrchestrationRead, WorktreeSetupSubscribeInput => Option<WorktreeSetupSnapshot>, EnvironmentAuthorizationError;
/// `worktreeSetup.cancel`
WorktreeSetupCancel = "worktreeSetup.cancel", Unary, OrchestrationOperate, WorktreeSetupCancelInput => WorktreeSetupCancelResult, EnvironmentAuthorizationError;
/// `vcs.pull`
VcsPull = "vcs.pull", Unary, SourceControlWrite, VcsPullInput => VcsPullResult, VcsPullError;
/// `vcs.refreshStatus`
VcsRefreshStatus = "vcs.refreshStatus", Unary, OrchestrationRead, VcsRefreshStatusInput => VcsRefreshStatusResponse, SubscribeVcsStatusError;
/// `git.runStackedAction`
GitRunStackedAction = "git.runStackedAction", Stream, SourceControlWrite, GitRunStackedActionInput => GitActionProgressEvent, SubscribeVcsStatusError;
/// `git.resolvePullRequest`
GitResolvePullRequest = "git.resolvePullRequest", Unary, OrchestrationRead, GitPullRequestRefInput => GitResolvePullRequestResult, SubscribeVcsStatusError;
/// `git.preparePullRequestThread`
GitPreparePullRequestThread = "git.preparePullRequestThread", Unary, SourceControlWrite, GitPreparePullRequestThreadInput => GitPreparePullRequestThreadResult, SubscribeVcsStatusError;
/// `vcs.listRefs`
VcsListRefs = "vcs.listRefs", Unary, OrchestrationRead, VcsListRefsInput => VcsListRefsResult, VcsPullError;
/// `vcs.createWorktree`
VcsCreateWorktree = "vcs.createWorktree", Unary, SourceControlWrite, VcsCreateWorktreeInput2 => VcsCreateWorktreeResult, VcsPullError;
/// `vcs.removeWorktree`
VcsRemoveWorktree = "vcs.removeWorktree", Unary, SourceControlWrite, VcsRemoveWorktreeInput => (), VcsPullError;
/// `vcs.createRef`
VcsCreateRef = "vcs.createRef", Unary, SourceControlWrite, VcsCreateRefInput => VcsCreateRefResult, VcsPullError;
/// `vcs.switchRef`
VcsSwitchRef = "vcs.switchRef", Unary, SourceControlWrite, VcsSwitchRefInput => VcsSwitchRefResult, VcsPullError;
/// `vcs.init`
VcsInit = "vcs.init", Unary, SourceControlWrite, VcsInitInput => (), VcsInitError;
/// `review.getBranchCommits`
ReviewGetBranchCommits = "review.getBranchCommits", Unary, FilesystemRead, ReviewBranchCommitsInput => ReviewBranchCommitsResult, ReviewGetBranchCommitsError;
/// `review.getDiffPreview`
ReviewGetDiffPreview = "review.getDiffPreview", Unary, FilesystemRead, ReviewDiffPreviewInput => ReviewDiffPreviewResult, ReviewGetBranchCommitsError;
/// `review.getDiffFileContents`
ReviewGetDiffFileContents = "review.getDiffFileContents", Unary, FilesystemRead, ReviewDiffFileContentsInput => ReviewDiffFileContentsResult, ReviewGetBranchCommitsError;
/// `terminal.open`
TerminalOpen = "terminal.open", Unary, TerminalOperate, TerminalOpenInput => TerminalSessionSnapshot, TerminalOpenError;
/// `terminal.attach`
TerminalAttach = "terminal.attach", Stream, TerminalOperate, TerminalAttachInput => TerminalAttachStreamEvent, TerminalOpenError;
/// `terminal.observe`
TerminalObserve = "terminal.observe", Stream, TerminalRead, TerminalObserveInput => TerminalAttachStreamEvent, TerminalOpenError;
/// `terminal.write`
TerminalWrite = "terminal.write", Unary, TerminalOperate, TerminalWriteInput => (), TerminalOpenError;
/// `terminal.resize`
TerminalResize = "terminal.resize", Unary, TerminalOperate, TerminalResizeInput => (), TerminalOpenError;
/// `terminal.clear`
TerminalClear = "terminal.clear", Unary, TerminalOperate, TerminalClearInput => (), TerminalOpenError;
/// `terminal.close`
TerminalClose = "terminal.close", Unary, TerminalOperate, TerminalCloseInput => (), TerminalOpenError;
/// `subscribeTerminalMetadata`
SubscribeTerminalMetadata = "subscribeTerminalMetadata", Stream, TerminalRead, Empty => TerminalMetadataStreamEvent, EnvironmentAuthorizationError;
/// `preview.open`
PreviewOpen = "preview.open", Unary, PreviewOperate, PreviewOpenInput => PreviewSessionSnapshot, PreviewOpenError;
/// `preview.resize`
PreviewResize = "preview.resize", Unary, PreviewOperate, PreviewResizeInput => PreviewSessionSnapshot, PreviewOpenError;
/// `preview.adjust`
PreviewAdjust = "preview.adjust", Unary, PreviewOperate, PreviewAdjustInput => PreviewSessionSnapshot, PreviewOpenError;
/// `preview.close`
PreviewClose = "preview.close", Unary, PreviewOperate, PreviewCloseInput => (), PreviewOpenError;
/// `preview.list`
PreviewList = "preview.list", Unary, OrchestrationRead, PreviewListInput => PreviewListResult, EnvironmentAuthorizationError;
/// `preview.clearProfile`
PreviewClearProfile = "preview.clearProfile", Unary, PreviewOperate, PreviewClearProfileInput => (), PreviewClearProfileError2;
/// `preview.reportProfiles`
PreviewReportProfiles = "preview.reportProfiles", Unary, PreviewOperate, PreviewReportProfilesInput => (), EnvironmentAuthorizationError;
/// `preview.reportStatus`
PreviewReportStatus = "preview.reportStatus", Unary, PreviewOperate, PreviewReportStatusInput => (), PreviewOpenError;
/// `subscribePreviewEvents`
SubscribePreviewEvents = "subscribePreviewEvents", Stream, OrchestrationRead, Empty => PreviewEvent, EnvironmentAuthorizationError;
/// `subscribeHtmlPreviewTheme`
SubscribeHtmlPreviewTheme = "subscribeHtmlPreviewTheme", Stream, OrchestrationRead, SubscribeHtmlPreviewThemeInput => lit::True, EnvironmentAuthorizationError;
/// `preview.stopLocalServer`
PreviewStopLocalServer = "preview.stopLocalServer", Unary, TerminalOperate, PreviewStopLocalServerInput => (), PreviewStopLocalServerError2;
/// `subscribeDiscoveredLocalServers`
SubscribeDiscoveredLocalServers = "subscribeDiscoveredLocalServers", Stream, OrchestrationRead, SubscribeDiscoveredLocalServersInput => DiscoveredLocalServerList, EnvironmentAuthorizationError;
/// `device.configure`
DeviceConfigure = "device.configure", Unary, SettingsWrite, DeviceConfigureInput => DeviceServiceState, DeviceConfigureError;
/// `device.list`
DeviceList = "device.list", Unary, OrchestrationRead, DeviceListInput => DeviceServiceState, DeviceConfigureError;
/// `device.testHost`
DeviceTestHost = "device.testHost", Unary, SettingsWrite, SshDeviceHostConfig => DeviceHostSummary, DeviceConfigureError;
/// `device.easAccount`
DeviceEasAccount = "device.easAccount", Unary, SettingsWrite, DeviceEasAccountInput => DeviceEasAccount, DeviceEasAccountError2;
/// `device.simlockIdentity`
DeviceSimlockIdentity = "device.simlockIdentity", Unary, SettingsWrite, DeviceSimlockIdentityInput => DeviceSimlockIdentity, DeviceSimlockIdentityError2;
/// `device.open`
DeviceOpen = "device.open", Unary, OrchestrationOperate, DeviceOpenInput => DeviceSession, DeviceConfigureError;
/// `device.close`
DeviceClose = "device.close", Unary, OrchestrationOperate, DeviceCloseInput => (), DeviceConfigureError;
/// `device.shutdown`
DeviceShutdown = "device.shutdown", Unary, OrchestrationOperate, DeviceShutdownInput => (), DeviceConfigureError;
/// `device.detail`
DeviceDetail = "device.detail", Unary, OrchestrationRead, DeviceDetailInput => DeviceDetail, DeviceConfigureError;
/// `device.action`
DeviceAction = "device.action", Unary, OrchestrationOperate, DeviceActionInput => DeviceDetail, DeviceConfigureError;
/// `subscribeDeviceState`
SubscribeDeviceState = "subscribeDeviceState", Stream, OrchestrationRead, Empty => DeviceServiceState, EnvironmentAuthorizationError;
/// `subscribeServerConfig`
SubscribeServerConfig = "subscribeServerConfig", Stream, OrchestrationRead, SubscribeServerConfigInput => ServerConfigStreamEvent, ServerGetConfigError;
/// `subscribeServerLifecycle`
SubscribeServerLifecycle = "subscribeServerLifecycle", Stream, OrchestrationRead, Empty => ServerLifecycleStreamEvent, EnvironmentAuthorizationError;
/// `subscribeAuthAccess`
SubscribeAuthAccess = "subscribeAuthAccess", Stream, AccessRead, Empty => AuthAccessStreamEvent, SubscribeAuthAccessError;
/// `subscribeResourceTelemetry`
SubscribeResourceTelemetry = "subscribeResourceTelemetry", Stream, DiagnosticsRead, Empty => ResourceTelemetrySnapshot, EnvironmentAuthorizationError;
/// `orchestration.dispatchCommand`
DispatchCommand = "orchestration.dispatchCommand", Unary, OrchestrationOperate, OrchestrationV2Command => OrchestrationV2DispatchCommandResult, DispatchCommandError;
/// `orchestration.getWorkflowScript`
GetWorkflowScript = "orchestration.getWorkflowScript", Unary, OrchestrationRead, OrchestrationV2GetWorkflowScriptInput => OrchestrationV2GetWorkflowScriptResult, GetWorkflowScriptError;
/// `orchestration.getNativeChildWork`
GetNativeChildWork = "orchestration.getNativeChildWork", Unary, OrchestrationRead, OrchestrationV2GetNativeChildWorkInput => OrchestrationV2GetNativeChildWorkResult, GetNativeChildWorkError;
/// `orchestration.stopWorkflow`
StopWorkflow = "orchestration.stopWorkflow", Unary, OrchestrationOperate, OrchestrationV2StopWorkflowInput => (), StopWorkflowError;
/// `orchestration.forceStopThread`
ForceStopThread = "orchestration.forceStopThread", Unary, OrchestrationOperate, OrchestrationV2ForceStopThreadInput => OrchestrationV2ForceStopThreadResult, ForceStopThreadError;
/// `orchestration.getTurnItem`
GetTurnItem = "orchestration.getTurnItem", Unary, OrchestrationRead, OrchestrationV2GetTurnItemInput => OrchestrationV2GetTurnItemResult, GetTurnItemError;
/// `orchestration.getTurnDiff`
GetTurnDiff = "orchestration.getTurnDiff", Unary, OrchestrationRead, OrchestrationGetTurnDiffInput => OrchestrationGetFullThreadDiffResult, GetTurnDiffError;
/// `orchestration.getFullThreadDiff`
GetFullThreadDiff = "orchestration.getFullThreadDiff", Unary, OrchestrationRead, OrchestrationGetFullThreadDiffInput => OrchestrationGetFullThreadDiffResult, GetFullThreadDiffError;
/// `orchestration.searchThreads`
SearchThreads = "orchestration.searchThreads", Unary, OrchestrationRead, OrchestrationV2SearchThreadsInput => OrchestrationV2SearchThreadsResult, SearchThreadsError;
/// `orchestration.searchThread`
SearchThread = "orchestration.searchThread", Unary, OrchestrationRead, OrchestrationV2SearchThreadInput => OrchestrationV2SearchThreadResult, SearchThreadError;
/// `orchestration.searchThreadStream`
SearchThreadStream = "orchestration.searchThreadStream", Stream, OrchestrationRead, OrchestrationV2SearchThreadInput => OrchestrationV2SearchThreadResult, SearchThreadError;
/// `orchestration.getArchivedShellSnapshot`
GetArchivedShellSnapshot = "orchestration.getArchivedShellSnapshot", Unary, OrchestrationRead, OrchestrationV2GetArchivedShellSnapshotInput => OrchestrationV2ArchivedShellSnapshot, GetArchivedShellSnapshotError;
/// `orchestration.getThreadFamily`
GetThreadFamily = "orchestration.getThreadFamily", Unary, OrchestrationRead, OrchestrationV2GetThreadFamilyInput => OrchestrationV2ThreadFamily, GetArchivedShellSnapshotError;
/// `orchestration.getThreadTitles`
GetThreadTitles = "orchestration.getThreadTitles", Unary, OrchestrationRead, OrchestrationV2GetThreadTitlesInput => IndexMap<ThreadId, String>, GetArchivedShellSnapshotError;
/// `orchestration.getThreadLinkMetadata`
GetThreadLinkMetadata = "orchestration.getThreadLinkMetadata", Unary, OrchestrationRead, OrchestrationV2GetThreadTitlesInput => IndexMap<ThreadId, OrchestrationV2ThreadLinkMetadata>, GetArchivedShellSnapshotError;
/// `orchestration.getWorktreeThreadIds`
GetWorktreeThreadIds = "orchestration.getWorktreeThreadIds", Unary, OrchestrationRead, OrchestrationV2GetWorktreeThreadIdsInput => OrchestrationV2WorktreeThreadIds, GetArchivedShellSnapshotError;
/// `orchestration.getOlderSettledThreads`
GetOlderSettledThreads = "orchestration.getOlderSettledThreads", Unary, OrchestrationRead, OrchestrationV2GetOlderSettledThreadsInput => OrchestrationV2OlderSettledThreadsPage, GetArchivedShellSnapshotError;
/// `orchestration.getThreadProjection`
GetThreadProjection = "orchestration.getThreadProjection", Unary, OrchestrationRead, OrchestrationV2GetThreadProjectionInput => OrchestrationV2ThreadProjection, GetTurnItemError;
/// `orchestration.launchThread`
LaunchThread = "orchestration.launchThread", Unary, OrchestrationOperate, OrchestrationV2ThreadLaunchInput => OrchestrationV2ThreadLaunchResult, LaunchThreadError;
/// `orchestration.subscribeShell`
SubscribeShell = "orchestration.subscribeShell", Stream, OrchestrationRead, OrchestrationV2SubscribeShellInput => OrchestrationV2ShellStreamItem, GetArchivedShellSnapshotError;
/// `orchestration.subscribeThread`
SubscribeThread = "orchestration.subscribeThread", Stream, OrchestrationRead, OrchestrationV2SubscribeThreadInput => OrchestrationV2ThreadStreamItem, GetTurnItemError;
/// `orchestration.subscribeCommandOutput`
SubscribeCommandOutput = "orchestration.subscribeCommandOutput", Stream, OrchestrationRead, OrchestrationV2SubscribeCommandOutputInput => OrchestrationV2CommandOutputFrame, SubscribeCommandOutputError;
/// `orchestration.subscribePromptSuggestion`
SubscribePromptSuggestion = "orchestration.subscribePromptSuggestion", Stream, OrchestrationRead, OrchestrationV2SubscribePromptSuggestionInput => Option<OrchestrationV2PromptSuggestion>, EnvironmentAuthorizationError;
}
