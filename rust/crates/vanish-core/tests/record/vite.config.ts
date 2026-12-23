// Runs the server's own tests with capture points spliced in while modules load.
// Nothing under apps/ or packages/ is written. See README.md in this folder.
import * as NodePath from "node:path";
import { defineConfig, mergeConfig } from "vite-plus";

import serverConfig from "../../../../../apps/server/vite.config.ts";

const repo = NodePath.resolve(import.meta.dirname, "../../../../..").replaceAll("\\", "/");
const server = `${repo}/apps/server`;
const hooks = `${NodePath.resolve(import.meta.dirname, "hooks.ts").replaceAll("\\", "/")}`;
const recording = Boolean(process.env.VANISH_RECORD_DIR);

type Splice = readonly [find: string, replace: string];
const core = "apps/server/src/orchestration-v2";

const splices: Record<string, ReadonlyArray<Splice>> = {
  "packages/provider-core/src/server/IdAllocator.ts": [
    ["return IdAllocatorV2.of({\n    allocate: {", "return __vr.ids({\n    allocate: {"],
  ],
  [`${core}/EventSink.ts`]: [
    ["return EventSinkV2.of({", "return __vr.sink(sql, {"],
    [
      "Effect.andThen(eventStore.publishCommitted(events)),",
      "Effect.andThen(__vr.committed(sql, events)),\n          Effect.andThen(eventStore.publishCommitted(events)),",
    ],
    [
      "yield* projectionStore.applyStoredEvents(storedEvents);",
      "yield* __vr.viaSink(projectionStore.applyStoredEvents(storedEvents));",
    ],
    [
      ": eventStore.publishCommitted([result.event]),",
      ": __vr.committedProject(sql, [result.event]).pipe(Effect.andThen(eventStore.publishCommitted([result.event]))),",
    ],
  ],
  [`${core}/ProjectionStore.ts`]: [
    ["return {\n      apply: (event) => apply(event),", "return __vr.projection(sql, {\n      apply: (event) => apply(event),"],
    ["} satisfies ProjectionStoreV2Shape;\n", "} satisfies ProjectionStoreV2Shape);\n"],
  ],
  [`${core}/ProviderEventIngestor.ts`]: [
    ["return ProviderEventIngestorV2.of({", "return __vr.ingestor(() => __vrSql.current, {"],
    [
      "const eventSink = yield* EventSink.EventSinkV2;",
      "const eventSink = yield* EventSink.EventSinkV2;\n    const __vrSql = { current: __vr.sqlFor(eventSink) };",
    ],
  ],
  [`${core}/EffectOutbox.ts`]: [["\n    return service;\n", "\n    return __vr.outbox(sql, service);\n"]],
  [`${core}/EffectWorker.ts`]: [
    ["return OrchestrationEffectExecutorV2.of({", "return __vr.executor({"],
  ],
  [`${core}/Orchestrator.ts`]: [
    [
      "const eventSink = yield* EventSinkV2;",
      "const eventSink = yield* EventSinkV2;\n  const __vrDeps: any = { eventSink };",
    ],
    [
      "const projects = yield* ProjectStore.ProjectStoreV2;",
      'const projects = __vr.spy("projects", yield* ProjectStore.ProjectStoreV2);',
    ],
    [
      "const providerAdapters = yield* ProviderAdapterRegistryV2;",
      'const providerAdapters = __vr.spy("adapters", yield* ProviderAdapterRegistryV2);',
    ],
    [
      "const providerSessions = yield* ProviderSessionManagerV2;",
      'const providerSessions = __vr.spy("sessions", yield* ProviderSessionManagerV2);',
    ],
    [
      "const runtimePolicy = yield* RuntimePolicyV2;",
      'const runtimePolicy = __vr.spy("runtimePolicy", yield* RuntimePolicyV2);\n  __vrDeps.serverSettings = serverSettings;',
    ],
    [
      "const plan = yield* dispatchOnce(command, cascadeIds, pendingRestartStop).pipe(",
      "const __vrStep = yield* __vr.begin(__vrDeps, command);\n    const plan = yield* __vr.planning(__vrStep, command, dispatchOnce(command, cascadeIds, pendingRestartStop)).pipe(",
    ],
    [
      "return yield* replayCommandReceipt(command, existingReceipt.value);",
      "return yield* __vr.replayed(__vrDeps, command, replayCommandReceipt(command, existingReceipt.value));",
    ],
  ],
};

const serverAnchor = `${server}/src/bin.ts`;

export default mergeConfig(
  serverConfig,
  defineConfig({
    root: server,
    ...(process.env.VANISH_CACHE_DIR ? { cacheDir: process.env.VANISH_CACHE_DIR } : {}),
    plugins: [
      {
        name: "vanish-record",
        enforce: "pre",
        async resolveId(source, importer) {
          // The hooks live outside the server package but use its copy of effect.
          if (importer?.replaceAll("\\", "/") === hooks && /^(effect|@t3tools)(\/|$)/.test(source)) {
            return this.resolve(source, serverAnchor, { skipSelf: true });
          }
          return undefined;
        },
        transform(code, id) {
          if (!recording) return undefined;
          const path = id.replaceAll("\\", "/").split("?")[0]!;
          const name = path.startsWith(`${repo}/`) ? path.slice(repo.length + 1) : "";
          const list = splices[name];
          if (!list) return undefined;
          let out = code.replaceAll("\r\n", "\n");
          for (const [find, replace] of list) {
            if (!out.includes(find)) throw new Error(`record: ${name} no longer contains ${find}`);
            out = out.replace(find, () => replace);
          }
          return { code: `import * as __vr from ${JSON.stringify(hooks)};\n${out}`, map: null };
        },
      },
    ],
    test: {
      server: { fs: { allow: [repo] } },
    },
  }),
);
