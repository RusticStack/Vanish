/**
 * "Replay (dev)": runs the dev replay agent through the shared ACP adapter, so UI checks and
 * replay fixtures need no paid model. Only dev servers start it.
 */
import {
  makeProviderSettingsSchema,
  ProviderDriverKind,
  TextGenerationError,
} from "@t3tools/contracts";
import { makeAcpAdapter, AcpProviderCapabilities } from "@t3tools/provider-acp/server/adapter";
import type { AcpAdapterRuntimeInput } from "@t3tools/provider-acp/server/adapter";
import * as AcpSessionRuntime from "@t3tools/provider-acp/server/AcpSessionRuntime";
import { makeAcpNativeLoggerFactory } from "@t3tools/provider-acp/server/nativeLogging";
import { findModelConfigOption } from "@t3tools/provider-acp/server/runtimeModel";
import { flattenSelectChoices } from "@t3tools/provider-acp/server/sessionConfig";
import {
  defaultProviderContinuationIdentity,
  type ProviderDriver,
} from "@t3tools/provider-core/server/driver";
import { ProviderDriverError } from "@t3tools/provider-core/server/errors";
import * as IdAllocator from "@t3tools/provider-core/server/IdAllocator";
import { mergeProviderInstanceEnvironment } from "@t3tools/provider-core/server/instanceEnvironment";
import { makeManualOnlyProviderMaintenanceCapabilities } from "@t3tools/provider-core/server/maintenanceResolver";
import { makeManagedServerProvider } from "@t3tools/provider-core/server/managedProvider";
import * as McpProviderSessions from "@t3tools/provider-core/server/McpProviderSessions";
import * as ProviderContinuationRequests from "@t3tools/provider-core/server/ProviderContinuationRequests";
import * as ProviderEventLoggers from "@t3tools/provider-core/server/ProviderEventLoggers";
import * as ProviderHost from "@t3tools/provider-core/server/ProviderHost";
import { buildServerProvider } from "@t3tools/provider-core/server/snapshotProbe";
import {
  haveProviderSnapshotSettingsChanged,
  makeProviderSnapshotSettingsSource,
  type ProviderSnapshotSettings,
} from "@t3tools/provider-core/server/snapshotSettings";
import * as TextGenerationOperations from "@t3tools/provider-core/server/textGenerationOperations";
import * as HostProcess from "@t3tools/shared/HostProcess";
import { createModelCapabilities } from "@t3tools/shared/model";
import { resolveSelfInvocation, type SelfInvocation } from "@t3tools/shared/nodeRuntime";
import type * as SecureRandom from "effect/crypto/SecureRandom";
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import type * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import type * as Path from "effect/Path";
import * as Result from "effect/Result";
import * as Schema from "effect/Schema";
import type * as Scope from "effect/Scope";
import * as ChildProcessSpawner from "effect/process/ChildProcessSpawner";
import type * as EffectAcpErrors from "effect-acp/errors";

import * as ServerConfig from "../../config.ts";
import { extractAcpSubagentSessionEvent } from "../acp/AcpSubagentSessions.ts";

export const DEV_REPLAY_PROVIDER = ProviderDriverKind.make("devReplay");
const DISPLAY_NAME = "Replay (dev)";

export const DevReplaySettings = makeProviderSettingsSchema(
  {
    enabled: Schema.Boolean.pipe(
      Schema.withDecodingDefault(Effect.succeed(true)),
      Schema.annotateKey({ providerSettingsForm: { hidden: true } }),
    ),
    /** The agent script and its flags; it runs under this server's Node. */
    commandArgs: Schema.Array(Schema.String).pipe(
      Schema.withDecodingDefault(Effect.succeed([])),
      Schema.annotateKey({ providerSettingsForm: { hidden: true } }),
    ),
  },
  { order: [] },
);
export type DevReplaySettings = typeof DevReplaySettings.Type;

const decodeDefaultSettings = Schema.decodeSync(DevReplaySettings);

export interface DevReplayAdapterOptions {
  readonly instanceId: Parameters<typeof makeAcpAdapter>[0]["instanceId"];
  readonly settings: DevReplaySettings;
  readonly environment: NodeJS.ProcessEnv;
  readonly selfInvocation: SelfInvocation;
  readonly nativeLogging?: Parameters<typeof makeAcpAdapter>[0]["nativeLogging"];
  readonly makeRuntime?: (
    input: AcpAdapterRuntimeInput,
  ) => Effect.Effect<
    AcpSessionRuntime.AcpSessionRuntime["Service"],
    EffectAcpErrors.AcpError,
    ChildProcessSpawner.ChildProcessSpawner | Scope.Scope
  >;
  readonly continuationRequests?: Parameters<typeof makeAcpAdapter>[0]["continuationRequests"];
  readonly assertComplete?: Effect.Effect<void, EffectAcpErrors.AcpError>;
}

const openRuntime = (options: AcpSessionRuntime.AcpSessionRuntimeOptions) =>
  Layer.build(AcpSessionRuntime.layer(options)).pipe(
    Effect.flatMap((context) =>
      Effect.service(AcpSessionRuntime.AcpSessionRuntime).pipe(Effect.provide(context)),
    ),
  );

const agentSpawn = Effect.fn("DevReplayDriver.agentSpawn")(function* (
  settings: DevReplaySettings,
  environment: NodeJS.ProcessEnv,
  cwd: string,
) {
  return {
    command: yield* HostProcess.ExecutablePath,
    args: settings.commandArgs,
    cwd,
    env: environment,
  };
});

export const makeDevReplayAdapter = Effect.fn("makeDevReplayAdapter")(function* (
  options: DevReplayAdapterOptions,
) {
  return yield* makeAcpAdapter({
    instanceId: options.instanceId,
    selfInvocation: options.selfInvocation,
    flavor: {
      driver: DEV_REPLAY_PROVIDER,
      capabilities: AcpProviderCapabilities,
      compactViaAdvertisedCommand: true,
      deferMcpTools: "proxy",
      // Both take effect only when the agent negotiates ACP v2.
      followAgentWorkState: true,
      extractSubagentSessionEvent: extractAcpSubagentSessionEvent,
      makeRuntime:
        options.makeRuntime ??
        (({ processEnvironment, ...input }) =>
          agentSpawn(
            options.settings,
            { ...options.environment, ...processEnvironment },
            input.cwd,
          ).pipe(
            Effect.flatMap((spawn) =>
              openRuntime({
                ...input,
                clientCapabilities: { ...input.clientCapabilities, plan: {} },
                spawn,
              }),
            ),
          )),
      ...(options.assertComplete === undefined ? {} : { assertComplete: options.assertComplete }),
    },
    ...(options.continuationRequests === undefined
      ? {}
      : { continuationRequests: options.continuationRequests }),
    ...(options.nativeLogging === undefined ? {} : { nativeLogging: options.nativeLogging }),
  });
});

/** The agent's scenarios, offered as its models. */
const readModels = Effect.fn("DevReplayDriver.readModels")(function* (
  settings: DevReplaySettings,
  environment: NodeJS.ProcessEnv,
  cwd: string,
) {
  const runtime = yield* openRuntime({
    spawn: yield* agentSpawn(settings, environment, cwd),
    cwd,
    clientInfo: { name: "t3-code", version: "0.0.0" },
  });
  const started = yield* runtime.start();
  const option = findModelConfigOption(yield* runtime.getConfigOptions);
  const offered =
    option?.type === "select"
      ? flattenSelectChoices(option.options).map(({ value, name }) => ({ slug: value, name }))
      : (started.sessionSetupResult.models?.availableModels ?? []).map(({ modelId, name }) => ({
          slug: modelId,
          name,
        }));
  return offered.map((model) => ({
    ...model,
    isCustom: false,
    capabilities: createModelCapabilities({ optionDescriptors: [] }),
  }));
}, Effect.scoped);

export type DevReplayDriverEnv =
  | ChildProcessSpawner.ChildProcessSpawner
  | SecureRandom.SecureRandom
  | FileSystem.FileSystem
  | Path.Path
  | IdAllocator.IdAllocatorV2
  | McpProviderSessions.McpProviderSessions
  | ProviderEventLoggers.ProviderEventLoggers
  | ProviderHost.ProviderHost
  | ServerConfig.ServerConfig;

export const DevReplayDriver: ProviderDriver<DevReplaySettings, DevReplayDriverEnv> = {
  driverKind: DEV_REPLAY_PROVIDER,
  metadata: { displayName: DISPLAY_NAME, hasDefaultInstance: false },
  configSchema: DevReplaySettings,
  defaultConfig: () => decodeDefaultSettings({}),
  create: Effect.fn("DevReplayDriver.create")(function* ({
    instanceId,
    displayName,
    accentColor,
    environment,
    enabled,
    config,
  }) {
    // The agent is an arbitrary local script, so a released server never runs it.
    if ((yield* ServerConfig.ServerConfig).devUrl === undefined) {
      return yield* new ProviderDriverError({
        driver: DEV_REPLAY_PROVIDER,
        instanceId,
        detail: "The replay agent runs on development servers only.",
      });
    }
    const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
    const host = yield* ProviderHost.ProviderHost;
    const settings = { ...config, enabled } satisfies DevReplaySettings;
    const processEnvironment = yield* mergeProviderInstanceEnvironment(
      environment,
      yield* HostProcess.Environment,
    );
    const executablePath = yield* HostProcess.ExecutablePath;
    const continuationIdentity = defaultProviderContinuationIdentity({
      driverKind: DEV_REPLAY_PROVIDER,
      instanceId,
    });
    const providerEventLoggers = yield* ProviderEventLoggers.ProviderEventLoggers;
    const makeNativeLogger = yield* makeAcpNativeLoggerFactory();
    const orchestrationAdapter = yield* makeDevReplayAdapter({
      instanceId,
      settings,
      environment: processEnvironment,
      selfInvocation: yield* resolveSelfInvocation(),
      continuationRequests: yield* ProviderContinuationRequests.ProviderContinuationRequests,
      nativeLogging: (threadId) =>
        makeNativeLogger({
          nativeEventLogger: providerEventLoggers.native,
          provider: DEV_REPLAY_PROVIDER,
          threadId,
        }),
    });

    const toSnapshot = Effect.fn("DevReplayDriver.toSnapshot")(function* (
      models: Effect.Success<ReturnType<typeof readModels>>,
      status: "ready" | "warning" | "error",
    ) {
      return {
        ...buildServerProvider({
          presentation: { displayName: DISPLAY_NAME },
          enabled,
          checkedAt: DateTime.formatIso(yield* DateTime.now),
          models,
          probe: {
            installed: status !== "error",
            version: null,
            status,
            auth: { status: "authenticated" },
          },
        }),
        instanceId,
        driver: DEV_REPLAY_PROVIDER,
        ...(displayName ? { displayName } : {}),
        ...(accentColor ? { accentColor } : {}),
        continuation: { groupKey: continuationIdentity.continuationKey },
        // Titles and other generated text go to a real provider instead.
        supportsTextGeneration: false,
      };
    });
    const snapshotSettings = yield* makeProviderSnapshotSettingsSource(settings);
    const snapshot = yield* makeManagedServerProvider<ProviderSnapshotSettings<DevReplaySettings>>({
      resolveMaintenance: () =>
        Effect.succeed(
          makeManualOnlyProviderMaintenanceCapabilities({
            provider: DEV_REPLAY_PROVIDER,
            packageName: null,
          }),
        ),
      getSettings: snapshotSettings.getSettings,
      streamSettings: snapshotSettings.streamSettings,
      haveSettingsChanged: haveProviderSnapshotSettingsChanged,
      initialSnapshot: () => toSnapshot([], "warning"),
      checkProvider: Effect.gen(function* () {
        const models = yield* Effect.result(
          readModels(settings, processEnvironment, host.paths.cwd).pipe(
            Effect.provideService(ChildProcessSpawner.ChildProcessSpawner, spawner),
            Effect.provideService(HostProcess.ExecutablePath, executablePath),
          ),
        );
        return Result.isSuccess(models)
          ? yield* toSnapshot(models.success, "ready")
          : yield* toSnapshot([], "error");
      }),
    }).pipe(
      Effect.mapError(
        (cause) =>
          new ProviderDriverError({
            driver: DEV_REPLAY_PROVIDER,
            instanceId,
            detail: "Could not prepare the replay agent's status.",
            cause,
          }),
      ),
    );

    return {
      instanceId,
      driverKind: DEV_REPLAY_PROVIDER,
      continuationIdentity,
      displayName,
      accentColor,
      enabled,
      snapshot,
      orchestrationAdapter,
      textGeneration: TextGenerationOperations.fromRunner(
        "DevReplayTextGeneration",
        TextGenerationOperations.withoutInvestigation(DISPLAY_NAME, (request) =>
          Effect.fail(
            new TextGenerationError({
              operation: request.operation,
              detail: "The replay agent writes no text.",
            }),
          ),
        ),
        { timesResponse: true },
      ),
    };
  }),
};
