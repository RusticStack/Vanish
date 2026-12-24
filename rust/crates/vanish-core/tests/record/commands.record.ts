// Commands the server's own tests never send, sent to its orchestrator: moving a thread to another
// machine, an answer that did not arrive, and the order of pinned threads.
import { it } from "@effect/vitest";
import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as DateTime from "effect/DateTime";
import * as SqlitePersistence from "@server/src/persistence/Sqlite.ts";
import * as EffectOutbox from "@server/src/orchestration-v2/EffectOutbox.ts";
import * as Orchestrator from "@server/src/orchestration-v2/Orchestrator.ts";
import * as ProjectionStore from "@server/src/orchestration-v2/ProjectionStore.ts";
import * as ProviderAdapterRegistry from "@server/src/orchestration-v2/ProviderAdapterRegistry.ts";
import * as ProviderReplayHarness from "@server/testkit/ProviderReplayHarness.ts";
import { CodexProviderCapabilities } from "@server/src/orchestration-v2/Adapters/CodexAdapterSupport.ts";

const adapter = {
  instanceId: "codex",
  driver: "codex",
  getCapabilities: () => Effect.succeed(CodexProviderCapabilities),
  planSelectionTransition: () => Effect.succeed({ type: "apply_on_next_turn" as const }),
} as any;
const database = SqlitePersistence.layerMemory;
const layer = Layer.mergeAll(
  database,
  ProjectionStore.layer.pipe(Layer.provide(NodeCrypto.layerDigest), Layer.provide(database)),
  EffectOutbox.layer.pipe(Layer.provide(database)),
  ProviderReplayHarness.layerWithRegistry(
    { name: "record-commands" } as any,
    ProviderAdapterRegistry.layerFromAdapters([adapter]),
    { databaseLayer: database, runEffectWorker: false },
  ),
);
const now = DateTime.makeUnsafe("2026-11-11T20:00:00.000Z");
const modelSelection = { instanceId: "codex", model: "gpt-5.1-codex" };

it.effect("sends them", () =>
  Effect.gen(function* () {
    const orchestrator: any = yield* Orchestrator.OrchestratorV2;
    const projections: any = yield* ProjectionStore.ProjectionStoreV2;
    let count = 0;
    // A refusal is an answer too: the capture points have it.
    const send = (type: string, threadId: string, more: object = {}) =>
      Effect.exit(
        orchestrator.dispatch({ type, commandId: `command:${++count}`, threadId, ...more }),
      );
    const create = (threadId: string) =>
      send("thread.create", threadId, {
        projectId: "project:record",
        title: threadId,
        modelSelection,
        runtimeMode: "full-access",
        interactionMode: "default",
        branch: null,
        worktreePath: null,
        createdBy: "user",
        creationSource: "web",
      });
    const apply = (threadId: string, type: string, payload: object) =>
      projections.apply({ id: `event:${++count}`, type, threadId, occurredAt: now, payload });

    const seed = Effect.fn("seed")(function* (scope: string, status = "running") {
      const threadId = `thread:${scope}`;
      const [run, root, turn, attempt] = ["run", "node", "turn", "attempt"].map((k) => `${k}:${scope}`);
      const providerThreadId = `provider-thread:${scope}`;
      yield* create(threadId);
      yield* apply(threadId, "provider-thread.updated", {
        id: providerThreadId, driver: "codex", providerInstanceId: "codex", providerSessionId: null,
        appThreadId: threadId, ownerNodeId: null,
        nativeThreadRef: { driver: "codex", nativeId: `native:${scope}`, strength: "strong" },
        nativeConversationHeadRef: null, status: "idle", firstRunOrdinal: 1, lastRunOrdinal: 1,
        handoffIds: [], forkedFrom: null, createdAt: now, updatedAt: now,
      });
      yield* apply(threadId, "run.created", {
        id: run, threadId, ordinal: 1, providerInstanceId: "codex", modelSelection, providerThreadId,
        userMessageId: `message:${scope}`, rootNodeId: root, activeAttemptId: attempt, status,
        requestedAt: now, startedAt: now, completedAt: status === "running" ? null : now,
        checkpointId: null, contextHandoffId: null,
      });
      const node = {
        id: root, threadId, runId: run, parentNodeId: null, rootNodeId: root, kind: "root_turn",
        status, countsForRun: true, providerThreadId, providerTurnId: turn, nativeItemRef: null,
        runtimeRequestId: null, checkpointScopeId: null, startedAt: now, completedAt: null,
      };
      yield* apply(threadId, "node.updated", node);
      yield* apply(threadId, "run-attempt.created", {
        id: attempt, runId: run, attemptOrdinal: 1, rootNodeId: root, providerInstanceId: "codex",
        providerThreadId, providerTurnId: turn, reason: "initial", status, startedAt: now, completedAt: null,
      });
      yield* apply(threadId, "provider-turn.updated", {
        id: turn, providerThreadId, nodeId: root, runAttemptId: attempt,
        nativeTurnRef: { driver: "codex", nativeId: turn, strength: "strong" },
        ordinal: 1, status, startedAt: now, completedAt: null,
      });
      return { threadId, run, root, node, turn, providerThreadId };
    });

    const { threadId, run, root, node, turn } = yield* seed("live");
    const move = (turnItemId: string, handoffStatus: string, more: object = {}) =>
      send("handoff_request.record", threadId, { runId: run, nodeId: root, turnItemId, handoffStatus, ...more });
    const ask = {
      environmentId: "environment:desk",
      label: "Desk",
      projectId: "project:desk",
      continuationPrompt: "Go on there.",
    };
    yield* move("card:plain", "pending");
    yield* move("card:full", "pending", ask);
    yield* move("card:full", "pending", ask);
    yield* move("card:full", "accepted", { ...ask, acceptedEnvironmentId: "environment:lap", acceptedLabel: "Laptop" });
    yield* move("card:full", "declined", ask);
    yield* move("card:full", "cancelled", ask);
    yield* move("card:plain", "declined");
    yield* move("card:late", "pending");
    yield* move("card:late", "cancelled", { nodeId: "node:other" });
    yield* move("card:stale", "pending", { nodeId: "node:other" });
    yield* move("card:lost", "pending", { runId: "run:other" });
    yield* move("card:late", "declined", { runId: "run:other" });
    yield* move("card:new-closed", "cancelled");
    yield* send("secret_request.record", threadId, {
      runId: run, nodeId: root, turnItemId: "card:secret", label: "Key", reason: "To sign in.", secretStatus: "pending",
    });
    yield* move("card:secret", "declined");
    const ended = yield* seed("ended", "completed");
    yield* send("handoff_request.record", ended.threadId, {
      runId: ended.run, nodeId: ended.root, turnItemId: "card:ended", handoffStatus: "pending",
    });
    yield* send("handoff_request.record", "thread:none", {
      runId: run, nodeId: root, turnItemId: "card:none", handoffStatus: "pending",
    });

    const request = (id: string, nodeId: string, kind = "command") =>
      apply(threadId, "runtime-request.updated", {
        id, nodeId, providerTurnId: turn, nativeRequestRef: null, kind, status: "resolved",
        responseCapability: { type: "live", providerSessionId: "session:live" },
        createdAt: now, resolvedAt: now,
      });
    yield* request("request:root", root);
    yield* apply(threadId, "node.updated", {
      ...node, id: "node:approval", parentNodeId: root, kind: "approval_request", status: "completed",
      countsForRun: false, runtimeRequestId: "request:own",
    });
    yield* request("request:own", "node:approval");
    yield* request("request:unknown-node", "node:gone");
    for (const requestId of ["request:root", "request:own", "request:unknown-node", "request:none", "request:own"]) {
      yield* send("runtime-request.delivery.fail", threadId, { requestId });
    }
    yield* send("runtime-request.delivery.fail", "thread:none", { requestId: "request:own" });

    for (const id of ["thread:one", "thread:two", "thread:three"]) yield* create(id);
    yield* send("thread.pin.reorder", "thread:one", { orderKey: "a0" });
    yield* send("thread.unpin", "thread:one");
    yield* send("thread.pin", "thread:one");
    yield* send("thread.pin", "thread:two", { orderKey: "a5" });
    yield* send("thread.pin", "thread:two", { orderKey: "a6" });
    yield* send("thread.pin.reorder", "thread:one", { orderKey: "a1" });
    yield* send("thread.pin.reorder", "thread:one", { orderKey: "a1" });
    yield* send("thread.unpin", "thread:one");
    yield* send("thread.unpin", "thread:one");
    yield* send("thread.pin", "thread:one");
    yield* send("thread.archive", "thread:two");
    for (const type of ["thread.pin", "thread.unpin"]) yield* send(type, "thread:two");
    yield* send("thread.pin.reorder", "thread:two", { orderKey: "a7" });
    yield* send("thread.active.reorder", "thread:two", { orderKey: "a7" });
    yield* send("thread.active.reorder", "thread:three", { orderKey: "b1" });
    for (const mode of ["plan", "plan", "default"]) {
      yield* send("thread.interaction-mode.set", "thread:three", { interactionMode: mode });
    }
    for (const enabled of [false, false, true]) {
      yield* send("thread.auto-settle.set", "thread:three", { enabled });
    }
    yield* send("thread.visit", "thread:three", { visitedAt: "2026-11-11T21:00:00.000Z" });
    yield* send("thread.visit", "thread:three", { visitedAt: "2026-11-11T20:30:00.000Z" });
    yield* send("thread.mark-unread", "thread:three");
    yield* send("thread.visit", ended.threadId, { visitedAt: "2026-11-11T21:00:00.000Z" });
    yield* send("thread.mark-unread", ended.threadId);
    yield* send("thread.unsnooze", "thread:three", { reason: "user" });
    yield* send("thread.unsettle", "thread:three", { reason: "user" });
    yield* send("thread.settle", "thread:three");
    yield* send("thread.pin", "thread:three");
    yield* send("thread.delete", "thread:one");
    for (const type of ["thread.pin", "thread.unpin", "thread.archive", "thread.settle", "thread.delete"]) {
      yield* send(type, "thread:one");
      yield* send(type, "thread:none");
    }
    yield* send("thread.pin.reorder", "thread:one", { orderKey: "a7" });
  }).pipe(Effect.provide(layer as any)) as any,
);
