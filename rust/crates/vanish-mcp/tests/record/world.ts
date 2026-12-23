// The server a recording runs against: the real services over one database in memory, no effect
// worker, stub provider adapters, and a registry whose tokens are "token:<thread id>".
import { NodeHttpServer } from "@effect/platform-node";
import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import {
  EnvironmentId,
  OrchestrationV2DomainEvent,
  ProviderDriverKind,
  ProviderInstanceId,
  ThreadId,
} from "@t3tools/contracts";
import * as McpProviderSessions from "@t3tools/provider-core/server/McpProviderSessions";
import * as SourceControlRateLimit from "@t3tools/source-control-core/server/SourceControlRateLimit";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";

import * as McpToolkitSupport from "@server/../testkit/McpToolkitSupport.ts";
import * as AssetSigner from "@server/assets/AssetSigner.ts";
import * as BackgroundPolicy from "@server/background/BackgroundPolicy.ts";
import * as HostPowerMonitor from "@server/background/HostPowerMonitor.ts";
import * as GitManager from "@server/git/GitManager.ts";
import * as McpSignIn from "@server/mcpApps/McpSignIn.ts";
import * as McpHttpServer from "@server/mcp/McpHttpServer.ts";
import * as McpSessionRegistry from "@server/mcp/McpSessionRegistry.ts";
import * as McpSignInNotices from "@server/mcp/McpSignInNotices.ts";
import * as WorktreeMcpService from "@server/mcp/WorktreeMcpService.ts";
import * as EnvironmentHandlers from "@server/mcp/toolkits/environment/handlers.ts";
import { EnvironmentToolkit } from "@server/mcp/toolkits/environment/tools.ts";
import * as WorkflowHandlers from "@server/mcp/toolkits/workflow/handlers.ts";
import { WorkflowToolkit } from "@server/mcp/toolkits/workflow/tools.ts";
import * as WorktreeHandlers from "@server/mcp/toolkits/worktree/handlers.ts";
import { WorktreeToolkit } from "@server/mcp/toolkits/worktree/tools.ts";
import { ClaudeProviderCapabilities } from "@server/orchestration-v2/Adapters/ClaudeAdapterSupport.ts";
import { CodexProviderCapabilities } from "@server/orchestration-v2/Adapters/CodexAdapterSupport.ts";
import * as EventSink from "@server/orchestration-v2/EventSink.ts";
import * as ProviderAdapterRegistry from "@server/orchestration-v2/ProviderAdapterRegistry.ts";
import * as PullRequestSyncReactor from "@server/orchestration-v2/PullRequestSyncReactor.ts";
import * as PullRequestFilesViewed from "@server/persistence/PullRequestFilesViewed.ts";
import * as PullRequestReviewGuides from "@server/persistence/PullRequestReviewGuides.ts";
import * as DocumentText from "@server/provider/DocumentText.ts";
import * as ProviderRegistryMock from "@server/provider/testUtils/providerRegistryMock.ts";
import * as PullRequestProviderRegistry from "@server/pullRequest/PullRequestProviderRegistry.ts";
import * as PullRequestReadCache from "@server/pullRequest/PullRequestReadCache.ts";
import * as PullRequestReviewGuideService from "@server/pullRequest/PullRequestReviewGuideService.ts";
import * as PullRequestService from "@server/pullRequest/PullRequestService.ts";
import * as DesktopTelemetryReceiver from "@server/resourceTelemetry/DesktopTelemetryReceiver.ts";
import * as HostResources from "@server/resourceTelemetry/HostResources.ts";
import * as NativeTelemetryClient from "@server/resourceTelemetry/NativeTelemetryClient.ts";
import * as VcsStatusBroadcaster from "@server/vcs/VcsStatusBroadcaster.ts";
import * as Workflows from "@server/workflows/Workflows.ts";
import * as WorkspaceFolders from "@server/workspace/WorkspaceFolders.ts";

import providers from "./providers.json" with { type: "json" };

export const environmentId = EnvironmentId.make("environment:recorded");

const adapter = (instance: string, driver: string, capabilities: any): any => ({
  instanceId: ProviderInstanceId.make(instance),
  driver: ProviderDriverKind.make(driver),
  getCapabilities: () => Effect.succeed(capabilities),
  planSelectionTransition: () => Effect.succeed({ type: "apply_on_next_turn" }),
  openSession: () => Effect.die("no provider runs in a recording"),
});

/** The threads that may call: provider instance and whether they are subagents. */
export const callers = new Map<string, { instance: string; subagent?: boolean }>();

const layerRegistry = Layer.succeed(
  McpSessionRegistry.McpSessionRegistry,
  McpSessionRegistry.McpSessionRegistry.of({
    issue: () => Effect.die("unused"),
    resolve: (token: string) =>
      Effect.sync(() => {
        const threadId = token.replace(/^token:/, "");
        const caller = callers.get(threadId);
        if (caller === undefined) return undefined;
        return {
          environmentId,
          requestNamespace: `session:${threadId}`,
          thread: {
            threadId: ThreadId.make(threadId),
            providerSessionId: `session:${threadId}`,
            providerInstanceId: ProviderInstanceId.make(caller.instance),
            subagent: caller.subagent === true,
          },
          client: undefined,
          capabilities: new Set([
            "orchestration",
            "worktree",
            "pull-requests",
            ...(caller.instance === "claudeAgent" ? ["background-wait"] : []),
          ]),
          issuedAt: 0,
        } as any;
      }),
    touch: () => Effect.void,
    revokeProviderSession: () => Effect.void,
    revokeThread: () => Effect.void,
    revokeAll: Effect.void,
  }),
);

export const world = (options: { settings?: any; workflows?: any }) => {
  const layerBase = McpToolkitSupport.makeMcpTestBaseLayer({
    prefix: "vanish-mcp-record-",
    name: "mcp-record",
    environmentDescriptor: {
      environmentId,
      label: "Recorded",
      platform: { os: "linux", arch: "x64" },
      serverVersion: "0.0.0",
      capabilities: { repositoryIdentity: false },
    } as any,
    settings: options.settings ?? {},
    adapterRegistry: ProviderAdapterRegistry.layerFromAdapters([
      adapter("codex", "codex", CodexProviderCapabilities),
      adapter("claudeAgent", "claudeAgent", ClaudeProviderCapabilities),
    ]),
    providerRegistry: ProviderRegistryMock.layer(providers as any),
  });
  const layerSupport = Layer.mergeAll(
    McpProviderSessions.layer,
    ProviderRegistryMock.layer(providers as any),
    DocumentText.layer,
    WorkspaceFolders.layer,
    AssetSigner.layer,
  ).pipe(Layer.provideMerge(layerBase));
  const layerPullRequests = PullRequestService.layer.pipe(
    Layer.provide(PullRequestProviderRegistry.layer),
    Layer.provide(PullRequestFilesViewed.layer),
    Layer.provide(PullRequestReadCache.layer),
    Layer.provide(SourceControlRateLimit.layer),
  );
  const layerGitManager = GitManager.layer.pipe(Layer.provide(layerPullRequests));
  const layerPulls = Layer.mergeAll(
    layerPullRequests,
    layerGitManager,
    PullRequestReviewGuideService.layer.pipe(
      Layer.provide(PullRequestReviewGuides.layer),
      Layer.provide(layerPullRequests),
    ),
    PullRequestSyncReactor.layer.pipe(
      Layer.provide(layerGitManager),
      Layer.provide(layerPullRequests),
    ),
  );
  const layerExtra = Layer.mergeAll(
    layerPulls,
    Layer.fresh(McpSignIn.layer).pipe(Layer.provide(McpSignInNotices.layer)),
    HostResources.layer.pipe(Layer.provide(NativeTelemetryClient.layerTest())),
    VcsStatusBroadcaster.layer.pipe(
      Layer.provide(
        BackgroundPolicy.layer.pipe(
          Layer.provide(HostPowerMonitor.layer),
          Layer.provide(DesktopTelemetryReceiver.layer),
        ),
      ),
      Layer.provide(VcsStatusBroadcaster.layerAutoPullPolicy),
    ),
    Layer.succeed(
      Workflows.Workflows,
      Workflows.Workflows.of({ ...Workflows.disabled, ...options.workflows }),
    ),
  );
  const layerServices = layerExtra.pipe(Layer.provideMerge(layerSupport));
  const registrations = Layer.mergeAll(
    McpHttpServer.layerOrchestratorToolkit,
    McpHttpServer.layerThreadToolkit,
    McpHttpServer.layerMessageToolkit,
    McpHttpServer.layerAttachmentToolkit,
    McpHttpServer.layerProjectRegistration,
    McpHttpServer.layerPullRequestsToolkit,
    McpHttpServer.toolkitRegistration(WorkflowToolkit, WorkflowHandlers.layer),
    McpHttpServer.toolkitRegistration(EnvironmentToolkit, EnvironmentHandlers.layer),
    McpHttpServer.toolkitRegistration(WorktreeToolkit, WorktreeHandlers.layer).pipe(
      Layer.provide(WorktreeMcpService.layer),
    ),
    McpHttpServer.layerToolSearch,
  );
  return { registrations, layerServices, layerRegistry };
};

const decodeEvents = Schema.decodeUnknownEffect(
  Schema.toCodecJson(Schema.Array(OrchestrationV2DomainEvent)),
);

export const seed = Effect.fn("seed")(function* (events: ReadonlyArray<unknown>) {
  const sink = yield* EventSink.EventSinkV2;
  yield* sink.write({ events: yield* decodeEvents(events) } as any);
});

export const layerHttp = NodeHttpServer.layerTest;
export const layerNode = Layer.mergeAll(NodeServices.layer, NodeCrypto.layer);
