// The layers of apps/server/src/provider/AgentContextBudget.test.ts.
import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import * as McpProviderSessions from "@t3tools/provider-core/server/McpProviderSessions";
import * as SecretResolverCore from "@t3tools/secret-provider-core/server/SecretResolver";
import * as FeatureFlags from "@t3tools/shared/FeatureFlags";
import * as SourceControlRateLimit from "@t3tools/source-control-core/server/SourceControlRateLimit";
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as PubSub from "effect/PubSub";
import * as Stream from "effect/Stream";
import { HttpClient, HttpClientResponse } from "effect/http";

import * as AssetSigner from "@server/assets/AssetSigner.ts";
import * as ServerSecretStore from "@server/auth/ServerSecretStore.ts";
import * as BackgroundPolicy from "@server/background/BackgroundPolicy.ts";
import * as HostPowerMonitor from "@server/background/HostPowerMonitor.ts";
import * as CheckpointStore from "@server/checkpointing/CheckpointStore.ts";
import * as ServerConfig from "@server/config.ts";
import * as DeviceService from "@server/device/DeviceService.ts";
import * as ServerEnvironment from "@server/environment/ServerEnvironment.ts";
import * as EnvironmentThemeService from "@server/environmentTheme.ts";
import * as HomeWidgets from "@server/homeWidgets.ts";
import * as GitManager from "@server/git/GitManager.ts";
import * as GitWorkflowService from "@server/git/GitWorkflowService.ts";
import * as IssueService from "@server/issue/IssueService.ts";
import * as IssueTrackerConnections from "@server/issue/IssueTrackerConnections.ts";
import * as IssueTrackerRegistry from "@server/issue/IssueTrackerRegistry.ts";
import * as McpHttpServer from "@server/mcp/McpHttpServer.ts";
import * as McpSessionRegistryTestkit from "@server/mcp/McpSessionRegistry.testkit.ts";
import * as PreviewAutomationBroker from "@server/mcp/PreviewAutomationBroker.ts";
import * as MilestoneHub from "@server/milestones/MilestoneHub.ts";
import * as PendingSettleScripts from "@server/orchestration-v2/PendingSettleScripts.ts";
import * as ProjectStore from "@server/orchestration-v2/ProjectStore.ts";
import * as ProjectionStoreV2 from "@server/orchestration-v2/ProjectionStore.ts";
import * as PullRequestSyncReactor from "@server/orchestration-v2/PullRequestSyncReactor.ts";
import * as RuntimeLayer from "@server/orchestration-v2/runtimeLayer.ts";
import * as ThreadIssueService from "@server/orchestration-v2/ThreadIssueService.ts";
import * as ThreadSearch from "@server/orchestration-v2/ThreadSearch.ts";
import * as ThreadViewers from "@server/orchestration-v2/ThreadViewers.ts";
import * as PeerForwarding from "@server/peer/PeerForwarding.ts";
import * as PeerLinkRequests from "@server/peer/PeerLinkRequests.ts";
import * as PeerLinks from "@server/peer/PeerLinks.ts";
import * as PeerMcpClient from "@server/peer/PeerMcpClient.ts";
import * as RemoteDelegation from "@server/peer/RemoteDelegation.ts";
import * as HandoffGit from "@server/peer/handoff/HandoffGit.ts";
import * as HandoffImport from "@server/peer/handoff/HandoffImport.ts";
import * as ThreadHandoff from "@server/peer/handoff/ThreadHandoff.ts";
import * as IssueTrackerBindings from "@server/persistence/IssueTrackerBindings.ts";
import * as PullRequestFilesViewed from "@server/persistence/PullRequestFilesViewed.ts";
import * as PullRequestReviewGuides from "@server/persistence/PullRequestReviewGuides.ts";
import * as SqlitePersistence from "@server/persistence/Sqlite.ts";
import * as ManagedPolicy from "@server/policy/ManagedPolicy.ts";
import * as DesktopBrowserChannel from "@server/preview/DesktopBrowserChannel.ts";
import * as PreviewManager from "@server/preview/Manager.ts";
import * as PortScanner from "@server/preview/PortScanner.ts";
import * as PreviewAgentActivity from "@server/preview/PreviewAgentActivity.ts";
import * as PreviewBrowser from "@server/preview/PreviewBrowser.ts";
import * as ServerBrowser from "@server/preview/ServerBrowser.ts";
import * as ProcessRunner from "@server/processRunner.ts";
import * as ProjectCloneTracker from "@server/project/ProjectCloneTracker.ts";
import * as ProjectEnrichmentService from "@server/project/ProjectEnrichmentService.ts";
import * as ProjectFaviconResolver from "@server/project/ProjectFaviconResolver.ts";
import * as RepositoryIdentityResolver from "@server/project/RepositoryIdentityResolver.ts";
import * as T3ProjectFileLoader from "@server/project/T3ProjectFileLoader.ts";
import * as WorktreeSetupTracker from "@server/project/WorktreeSetupTracker.ts";
import * as PullRequestProviderRegistry from "@server/pullRequest/PullRequestProviderRegistry.ts";
import * as PullRequestReadCache from "@server/pullRequest/PullRequestReadCache.ts";
import * as PullRequestReviewGuideService from "@server/pullRequest/PullRequestReviewGuideService.ts";
import * as PullRequestService from "@server/pullRequest/PullRequestService.ts";
import * as HostResources from "@server/resourceTelemetry/HostResources.ts";
import * as NativeTelemetryClient from "@server/resourceTelemetry/NativeTelemetryClient.ts";
import * as ServerSettings from "@server/serverSettings.ts";
import * as SourceControlBuiltInDrivers from "@server/sourceControl/builtInDrivers.ts";
import * as ServerSourceControlHost from "@server/sourceControl/ServerSourceControlHost.ts";
import * as SourceControlProviderRegistry from "@server/sourceControl/SourceControlProviderRegistry.ts";
import * as SourceControlRepositoryService from "@server/sourceControl/SourceControlRepositoryService.ts";
import * as TerminalManager from "@server/terminal/Manager.ts";
import * as TextGeneration from "@server/textGeneration/TextGeneration.ts";
import * as GitVcsDriver from "@server/vcs/GitVcsDriver.ts";
import * as VcsDriverRegistry from "@server/vcs/VcsDriverRegistry.ts";
import * as VcsProcess from "@server/vcs/VcsProcess.ts";
import * as VcsProjectConfig from "@server/vcs/VcsProjectConfig.ts";
import * as VcsStatusBroadcaster from "@server/vcs/VcsStatusBroadcaster.ts";
import * as WorkflowForge from "@server/workflows/WorkflowForge.ts";
import * as LayoutCommandApprovals from "@server/workspace/LayoutCommandApprovals.ts";
import * as TaskFolders from "@server/workspace/TaskFolders.ts";
import * as TaskFolderStore from "@server/workspace/TaskFolderStore.ts";
import * as WorkspaceFolders from "@server/workspace/WorkspaceFolders.ts";
import * as WorkspacePaths from "@server/workspace/WorkspacePaths.ts";
import * as DocumentText from "@server/provider/DocumentText.ts";
import * as ModelManifest from "@server/provider/ModelManifest.ts";
import * as ProviderInstallationGate from "@server/provider/ProviderInstallationGate.ts";
import * as ProviderInstanceRegistry from "@server/provider/ProviderInstanceRegistry.ts";
import * as ProviderRegistry from "@server/provider/ProviderRegistry.ts";

const layerOfflineHttpClient = Layer.succeed(
  HttpClient.HttpClient,
  HttpClient.make((request) =>
    Effect.succeed(HttpClientResponse.fromWeb(request, new Response(null, { status: 404 }))),
  ),
);

const layerEmptyProviderInstanceRegistry = Layer.succeed(
  ProviderInstanceRegistry.ProviderInstanceRegistry,
  {
    getInstance: () => Effect.undefined,
    listInstances: Effect.succeed([]),
    listUnavailable: Effect.succeed([]),
    streamChanges: Stream.empty,
    subscribeChanges: Effect.flatMap(PubSub.unbounded<void>(), PubSub.subscribe),
  },
);

const layerHostPowerMonitor = Layer.succeed(
  HostPowerMonitor.HostPowerMonitor,
  HostPowerMonitor.HostPowerMonitor.of({
    snapshot: Effect.succeed({
      source: "unknown",
      idle: "unknown",
      idleSeconds: null,
      locked: "unknown",
      suspended: false,
      onBattery: "unknown",
      lowPowerMode: "unknown",
      thermalState: "unknown",
      stale: true,
      updatedAt: DateTime.makeUnsafe("1970-01-01T00:00:00.000Z"),
    }),
    report: () => Effect.void,
    streamChanges: Stream.empty,
  }),
);

const layerRoot = Layer.mergeAll(
  NodeServices.layer,
  NodeCrypto.layer,
  layerOfflineHttpClient,
  FeatureFlags.layer,
  ManagedPolicy.layerTest(),
  ServerSettings.layerTest(),
  ModelManifest.layerTest,
  ProviderRegistry.layerEmpty,
  layerEmptyProviderInstanceRegistry,
  ProviderInstallationGate.layer,
  ThreadViewers.layer,
  MilestoneHub.layer,
  WorktreeSetupTracker.layer,
  PortScanner.layerTest,
  McpProviderSessions.layer,
  McpSessionRegistryTestkit.layer,
  NativeTelemetryClient.layerTest(),
  Layer.succeed(WorkflowForge.WorkflowForge, WorkflowForge.unavailable),
);

const layerBase = Layer.mergeAll(
  ProcessRunner.layer,
  SqlitePersistence.layerMemory,
  BackgroundPolicy.layer.pipe(Layer.provide(layerHostPowerMonitor)),
  SecretResolverCore.layer({ drivers: [], secretProviders: Effect.succeed({}) }),
  ServerConfig.layerTest(process.cwd(), { prefix: "t3-agent-context-budget-" }),
).pipe(Layer.provideMerge(layerRoot));

const layerSecrets = Layer.mergeAll(
  ServerSecretStore.layer,
  VcsProcess.layer,
  WorkspacePaths.layer,
  T3ProjectFileLoader.layer,
).pipe(Layer.provideMerge(layerBase));

const layerIdentityAndStores = Layer.mergeAll(
  ServerEnvironment.layer,
  AssetSigner.layer,
  DocumentText.layer,
  EnvironmentThemeService.layer,
  HomeWidgets.layer,
  HostResources.layer,
  ProjectStore.layer,
  ProjectionStoreV2.layer,
  PendingSettleScripts.layer,
  ThreadSearch.layer,
  PreviewManager.layer,
  PreviewBrowser.layer,
  PreviewAutomationBroker.layer,
  DesktopBrowserChannel.layer,
  PreviewAgentActivity.layer,
  VcsProjectConfig.layer,
  TaskFolderStore.layer,
  LayoutCommandApprovals.layer,
  SourceControlRateLimit.layer,
  PullRequestFilesViewed.layer,
  PullRequestReadCache.layer,
  PullRequestReviewGuides.layer,
  IssueTrackerBindings.layer,
  ProjectFaviconResolver.layer,
  RepositoryIdentityResolver.layer,
).pipe(Layer.provideMerge(layerSecrets));

const layerVcs = Layer.mergeAll(
  ServerBrowser.layer,
  GitVcsDriver.layer,
  VcsDriverRegistry.layer,
  Layer.effect(DeviceService.DeviceService, DeviceService.makeWithHosts(new Map())),
  Layer.effect(
    TerminalManager.TerminalManager,
    Effect.flatMap(ServerConfig.ServerConfig, (config) =>
      TerminalManager.makeWithOptions({
        logsDir: config.terminalLogsDir,
        ptyAdapter: { spawn: () => Effect.die("unused pty") },
      }),
    ),
  ),
).pipe(Layer.provideMerge(layerIdentityAndStores));

const layerSourceControlDrivers = Layer.mergeAll(
  SourceControlBuiltInDrivers.layer,
  ServerSourceControlHost.layer,
  CheckpointStore.layer,
  WorkspaceFolders.layer,
).pipe(Layer.provideMerge(layerVcs));

const layerSourceControl = Layer.mergeAll(
  SourceControlProviderRegistry.layer,
  PullRequestProviderRegistry.layer,
  IssueTrackerRegistry.layer,
  ProjectEnrichmentService.layer,
).pipe(Layer.provideMerge(layerSourceControlDrivers));

const layerRepos = Layer.mergeAll(
  SourceControlRepositoryService.layer,
  IssueTrackerConnections.layer,
  TextGeneration.layer,
).pipe(Layer.provideMerge(layerSourceControl));

const layerProjectsAndGit = Layer.mergeAll(
  ProjectCloneTracker.layer,
  RuntimeLayer.layerProjectSetupScriptRunner,
).pipe(Layer.provideMerge(layerRepos));

const layerGitAndProjectService = RuntimeLayer.layerProjectService.pipe(
  Layer.provideMerge(layerProjectsAndGit),
);

const layerPullRequestsAndIssues = Layer.mergeAll(
  PullRequestService.layer,
  IssueService.layer,
).pipe(Layer.provideMerge(layerGitAndProjectService));

const layerGit = Layer.mergeAll(GitManager.layer, PullRequestReviewGuideService.layer).pipe(
  Layer.provideMerge(layerPullRequestsAndIssues),
);

const layerGitWorkflow = GitWorkflowService.layer.pipe(Layer.provideMerge(layerGit));

const layerVcsStatusAndTasks = Layer.mergeAll(
  VcsStatusBroadcaster.layer.pipe(Layer.provide(VcsStatusBroadcaster.layerAutoPullPolicy)),
  TaskFolders.layer,
).pipe(Layer.provideMerge(layerGitWorkflow));

const layerRuntime = RuntimeLayer.layerProduction.pipe(Layer.provideMerge(layerVcsStatusAndTasks));

const layerPeerCore = Layer.mergeAll(PeerLinks.layer, HandoffGit.layer).pipe(
  Layer.provideMerge(layerRuntime),
);

const layerPeerClients = PeerMcpClient.layer.pipe(Layer.provideMerge(layerPeerCore));

const layerPeerForwarding = PeerForwarding.layer.pipe(Layer.provideMerge(layerPeerClients));

const layerPeersAndHandoff = Layer.mergeAll(
  PeerLinkRequests.layer,
  RemoteDelegation.layer,
  ThreadHandoff.layer,
  HandoffImport.layer,
  ThreadIssueService.layer,
).pipe(Layer.provideMerge(layerPeerForwarding));

export const layerAdvertisedTools = McpHttpServer.layerTools.pipe(
  Layer.provideMerge(McpHttpServer.layerInProcessMcpServer),
  Layer.provide(PullRequestSyncReactor.layer),
  Layer.provide(layerPeersAndHandoff),
);

