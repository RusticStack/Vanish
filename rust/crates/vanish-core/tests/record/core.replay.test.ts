// Phase two: applies recorded event batches to an empty database with the server's own store,
// then records what a client reads back and what its subscriptions receive.
// Run through replay.config.ts after post.mjs has written the scenario file.
import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import { it } from "@effect/vitest";
import * as Contracts from "@t3tools/contracts";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as PubSub from "effect/PubSub";
import * as Schema from "effect/Schema";
import * as Stream from "effect/Stream";

import * as SqlitePersistence from "../../../../../apps/server/src/persistence/Sqlite.ts";
import * as OrchestrationEventStore from "../../../../../apps/server/src/persistence/OrchestrationEventStore.ts";
import * as EventSink from "../../../../../apps/server/src/orchestration-v2/EventSink.ts";
import * as EventStore from "../../../../../apps/server/src/orchestration-v2/EventStore.ts";
import * as ProjectionStore from "../../../../../apps/server/src/orchestration-v2/ProjectionStore.ts";
import * as ProjectStore from "../../../../../apps/server/src/orchestration-v2/ProjectStore.ts";
import * as ThreadSearch from "../../../../../apps/server/src/orchestration-v2/ThreadSearch.ts";
import * as HistoryPaging from "../../../../../apps/server/src/orchestration-v2/threadHistoryPaging.ts";
import * as ThreadStream from "../../../../../apps/server/src/orchestration-v2/ThreadStream.ts";
import * as ThreadManagementService from "../../../../../apps/server/src/orchestration-v2/ThreadManagementService.ts";
import * as WireProjection from "../../../../../apps/server/src/orchestration-v2/WireProjection.ts";
import * as ProjectService from "../../../../../apps/server/src/project/ProjectService.ts";
import * as ProjectEnrichmentService from "../../../../../apps/server/src/project/ProjectEnrichmentService.ts";
import * as ws from "../../../../../apps/server/src/ws.ts";
import { plain } from "./hooks.ts";

const fs = process.getBuiltinModule("node:fs");
const zlib = process.getBuiltinModule("node:zlib");
const scenarioFile = process.env.VANISH_SCENARIOS!;
const outDir = process.env.VANISH_FIXTURES!;

const database = SqlitePersistence.layerMemory;
const applicationEvents = OrchestrationEventStore.layer.pipe(Layer.provideMerge(database));
const stores = Layer.mergeAll(
  EventStore.layerFromOrchestrationEventStore.pipe(Layer.provideMerge(applicationEvents)),
  ProjectionStore.layer.pipe(Layer.provide(NodeCrypto.layerDigest)),
  ProjectStore.layer,
  ThreadSearch.layer,
).pipe(Layer.provideMerge(database));
const storeLayer = EventSink.layer.pipe(Layer.provideMerge(stores));

const codec = (schema: any) => (schema ? Schema.encodeUnknownSync(Schema.toCodecJson(schema)) : undefined);
const encoder = (schema: any) => {
  const encode = codec(schema);
  return (value: unknown) => {
    try {
      return encode ? encode(value) : plain(value);
    } catch (cause) {
      return { notEncodable: String(cause).slice(0, 300) };
    }
  };
};
const C = Contracts as any;
const encodeProjection = encoder(C.OrchestrationV2ThreadProjection);
const encodeShell = encoder(C.OrchestrationV2ThreadShell);
const encodeThreadItem = encoder(C.OrchestrationV2ThreadStreamItem);
const encodeShellItem = encoder(C.OrchestrationV2ShellStreamItem);
const encodePage = encoder(C.OrchestrationV2ThreadHistoryPage);
const decodeEvent = Schema.decodeUnknownSync(C.OrchestrationV2DomainEventJson);

const counts = { scenarios: 0, streamCases: 0, skipped: {} as Record<string, number> };
const skip = (why: string) => {
  counts.skipped[why] = (counts.skipped[why] ?? 0) + 1;
};
const projectionLines: string[] = [];
const streamLines: string[] = [];

const tried = <A>(effect: Effect.Effect<A, unknown, any>) =>
  effect.pipe(
    Effect.map((value) => ({ ok: value })),
    Effect.catchCause((cause) => Effect.succeed({ failed: String(cause).split("\n")[0]!.slice(0, 300) })),
  );
const shown = (result: any, encode: (value: any) => unknown) =>
  "ok" in result ? encode(result.ok) : result;

const run = (scenario: any, index: number) =>
  Effect.gen(function* () {
    const sink = yield* EventSink.EventSinkV2;
    const store = yield* ProjectionStore.ProjectionStoreV2;
    const projects = yield* ProjectStore.ProjectStoreV2;
    const events = yield* OrchestrationEventStore.OrchestrationEventStore;
    const search = yield* ThreadSearch.ThreadSearch;
    const enrichmentChanges = yield* PubSub.unbounded<any>();

    const management: any = {
      ensureLegacyTranscript: () => Effect.void,
      getThreadSnapshot: store.getThreadSnapshot,
      getThreadSnapshotWindow: store.getThreadSnapshotWindow,
      getThreadShell: store.getThreadShell,
      getShellSnapshot: store.getShellSnapshot,
      readShellSnapshot: store.readShellSnapshot,
      listActiveShellIndex: store.listActiveShellIndex,
      listActiveSubagentThreadIds: store.listActiveSubagentThreadIds,
      streamStoredEventsFrom: (input: any) => sink.stream({ ...input, bounded: true }),
    };
    const services = Layer.mergeAll(
      Layer.succeed(ThreadManagementService.ThreadManagementService, management),
      Layer.succeed(ProjectService.ProjectService, {
        getShell: (id: string) =>
          Effect.map(projects.listShells(), (all: any) =>
            Option.fromNullishOr(all.find((p: any) => p.id === id)),
          ),
      } as any),
      Layer.succeed(ProjectEnrichmentService.ProjectEnrichmentService, {
        subscribeChanges: PubSub.subscribe(enrichmentChanges),
        getAvailable: () =>
          Effect.succeed({ repositoryIdentity: null, faviconPath: null, repositoryIdentityResolved: false }),
      } as any),
    );

    // ---- decode the recorded batches
    const batches: any[] = [];
    for (const batch of scenario.batches) {
      if (batch.project) {
        batches.push({ project: batch.project });
        continue;
      }
      const list: any[] = [];
      const commandId = (batch.events ?? [])[0]?.commandId ?? undefined;
      for (const raw of batch.events ?? batch.apply ?? []) {
        try {
          list.push(decodeEvent(raw.event ?? raw));
        } catch {
          skip("event not decodable");
        }
      }
      if (list.length > 0) batches.push({ events: list, commandId });
    }
    const threadIds = [
      ...new Set(batches.flatMap((b) => (b.events ?? []).map((e: any) => e.threadId as string))),
    ];
    const main = threadIds[0];
    if (!main) return skip("no thread events");

    // Reads join the project row, which tests that write events directly never create.
    const known = new Set(batches.flatMap((b) => (b.project ?? []).map((e: any) => e.aggregateId)));
    const missing = new Set<string>(
      batches.flatMap((b) =>
        (b.events ?? []).flatMap((e: any) =>
          e.type === "thread.created" && !known.has(e.payload.projectId) ? [e.payload.projectId] : [],
        ),
      ),
    );
    if (missing.size > 0) {
      batches.unshift({
        project: [...missing].map((projectId) => ({
          eventId: `event:replay-project:${projectId}`,
          aggregateKind: "project",
          aggregateId: projectId,
          occurredAt: "1970-01-01T00:00:00.000Z",
          commandId: null,
          causationEventId: null,
          correlationId: null,
          metadata: {},
          type: "project.created",
          payload: {
            projectId,
            title: projectId,
            workspaceRoot: "/work/replay",
            defaultModelSelection: null,
            scripts: [],
            createdAt: "1970-01-01T00:00:00.000Z",
            updatedAt: "1970-01-01T00:00:00.000Z",
          },
        })),
      });
    }

    const applied: any[] = [];
    const sequences: number[] = [];
    const apply = (batch: any) =>
      Effect.gen(function* () {
        if (batch.project) {
          const stored: any[] = [];
          for (const event of batch.project) {
            const { sequence: _, ...rest } = event;
            const appended = yield* events.appendProjectEvent(rest);
            yield* projects.apply(appended);
            yield* events.publishCommitted([appended]);
            stored.push(plain(appended));
          }
          // One entry per batch: the stream steps count entries.
          applied.push({ project: stored });
          return;
        }
        const stored: any = yield* sink.write({
          events: batch.events,
          ...(batch.commandId ? { commandId: batch.commandId } : {}),
        });
        const list = Array.isArray(stored) ? stored : stored.storedEvents;
        sequences.push(...list.map((s: any) => s.sequence));
        applied.push({ events: plain(list) });
      });

    // ---- subscriptions, opened once the main thread exists
    const withStreams = index % 3 === 0;
    const subscriptions: Array<{ name: string; input: unknown; items: unknown[]; fiber: any }> = [];
    const open = (name: string, input: any, stream: any, encode: (v: unknown) => unknown) =>
      Effect.gen(function* () {
        const items: unknown[] = [];
        const fiber = yield* Stream.unwrap(stream).pipe(
          Stream.runForEach((item) => Effect.sync(() => items.push(encode(item)))),
          Effect.provide(services),
          Effect.catchCause((cause) =>
            Effect.sync(() => items.push({ failed: String(cause).split("\n")[0]!.slice(0, 300) })),
          ),
          Effect.forkScoped,
        );
        subscriptions.push({ name, input, items, fiber });
      });
    const settle = Effect.sleep("90 millis");
    const steps: Array<{ after: number; received: number[] }> = [];
    const step = (after: number) =>
      Effect.gen(function* () {
        yield* settle;
        steps.push({ after, received: subscriptions.map((s) => s.items.length) });
      });

    const first = batches.findIndex((b) => (b.events ?? []).some((e: any) => e.threadId === main));
    for (let i = 0; i <= first; i++) yield* apply(batches[i]);
    if (withStreams) {
      const full = { threadId: main, requestCompletionMarker: true };
      const bounded = {
        threadId: main,
        requestCompletionMarker: true,
        acceptBoundedSnapshot: true,
        acceptTextDeltas: true,
        acceptDeferredWork: true,
      };
      yield* open("thread", full, ws.subscribeOrchestrationV2Thread(full as any), encodeThreadItem);
      yield* open("threadBounded", bounded, ws.subscribeOrchestrationV2Thread(bounded as any), encodeThreadItem);
      const shell = { requestCompletionMarker: true };
      yield* open("shell", shell, ws.subscribeOrchestrationV2Shell(shell), encodeShellItem);
      yield* step(first + 1);
    }
    for (let i = first + 1; i < batches.length; i++) {
      yield* apply(batches[i]);
      if (withStreams) yield* step(i + 1);
    }

    // ---- reads
    const reads: any = { threads: {} };
    for (const id of threadIds.slice(0, 3)) {
      const threadId = id as any;
      const full = yield* tried(store.getThreadSnapshot(threadId));
      const window = yield* tried(
        store.getThreadSnapshotWindow(threadId, { rowLimit: 12, userTurnLimit: 2 } as any),
      );
      const entry: any = {
        snapshot: shown(full, (v) => ({
          snapshotSequence: v.snapshotSequence,
          projection: encodeProjection(WireProjection.projectThreadProjectionForWire(v.projection)),
        })),
        // The window as the first subscription frame shows it, cursor included.
        window: shown(window, (v) =>
          encodeThreadItem(
            ThreadStream.buildBoundedThreadStreamSnapshot({
              ...v,
              compactTurnItems: false,
              dedupeBodies: false,
              compactIds: false,
              compactItemBodies: false,
              pruneOffWindowMessages: false,
            } as any),
          ),
        ),
        shell: shown(yield* tried(store.getThreadShell(threadId)), (v) => (v ? encodeShell(v) : null)),
        history: [],
      };
      // Short threads never get a cursor from their first window, so anchor one at three quarters.
      const items: any[] = (full as any).ok?.projection.turnItems ?? [];
      const anchor = Math.floor(items.length * 0.75);
      let cursor: string | null | undefined =
        entry.window?.historyCursor ??
        (items.length >= 4
          ? HistoryPaging.encodeThreadHistoryCursor({
              snapshotSequence: (full as any).ok.snapshotSequence,
              sourceThreadId: threadId,
              sourceItemId: items[anchor].id,
              position: anchor,
              ordinal: items[anchor].ordinal,
            })
          : undefined);
      for (let page = 0; cursor && page < 3; page++) {
        const result: any = yield* tried(store.getThreadHistoryPage(threadId, cursor));
        entry.history.push({ cursor, page: shown(result, encodePage) });
        cursor = result.ok?.nextCursor;
      }
      entry.timeline = shown(yield* tried(store.getTimelinePage(threadId, { limit: 5 })), plain);
      const word = JSON.stringify(entry.snapshot).match(/"text":"[^"\\]*?\b([A-Za-z]{4,})/)?.[1];
      if (word) {
        entry.find = { query: word, result: shown(yield* tried(store.searchThread({ threadId, query: word } as any)), plain) };
        reads.search ??= { query: word, result: shown(yield* tried(search.search({ query: word, limit: 20 } as any)), plain) };
      }
      reads.threads[id] = entry;
    }
    const shellSnapshot = yield* tried(store.getShellSnapshot());
    reads.shell = shown(shellSnapshot, plain);
    reads.olderSettled = shown(
      yield* tried(
        store.listOlderSettledThreads({ before: { settledAt: "9999-01-01T00:00:00.000Z", threadId: "~" }, limit: 5 } as any),
      ),
      plain,
    );

    projectionLines.push(JSON.stringify({ k: "case", test: scenario.test, batches: applied, reads }));
    counts.scenarios++;

    if (withStreams) {
      const middle = sequences[Math.floor(sequences.length / 2)] ?? 0;
      const last = sequences.at(-1) ?? 0;
      for (const [name, afterSequence] of [["resumeMiddle", middle], ["resumeLatest", last]] as const) {
        const input = { threadId: main, afterSequence, requestCompletionMarker: true };
        yield* open(name, input, ws.subscribeOrchestrationV2Thread(input as any), encodeThreadItem);
        const shell = { afterSequence, requestCompletionMarker: true };
        yield* open(`shell${name}`, shell, ws.subscribeOrchestrationV2Shell(shell), encodeShellItem);
      }
      yield* settle;
      yield* settle;
      streamLines.push(
        JSON.stringify({
          k: "case",
          test: scenario.test,
          scenario: counts.scenarios - 1,
          steps,
          subscriptions: subscriptions.map(({ name, input, items }) => ({ name, input, items })),
        }),
      );
      counts.streamCases++;
      for (const { fiber } of subscriptions) yield* Fiber.interrupt(fiber);
    }
  });

it.live(
  "records projections and streams",
  () =>
    Effect.gen(function* () {
      const scenarios = fs.readFileSync(scenarioFile, "utf8").split("\n").filter(Boolean);
      for (const [index, line] of scenarios.entries()) {
        yield* run(JSON.parse(line), index).pipe(
          Effect.scoped,
          Effect.provide(Layer.fresh(storeLayer)),
          Effect.timeout("60 seconds"),
          Effect.catchCause((cause) => Effect.sync(() => skip(String(cause).split("\n")[0]!.slice(0, 160)))),
        );
      }
      fs.writeFileSync(`${outDir}/projections.jsonl.gz`, zlib.gzipSync(projectionLines.join("\n") + "\n", { level: 9 }));
      fs.writeFileSync(`${outDir}/streams.jsonl.gz`, zlib.gzipSync(streamLines.join("\n") + "\n", { level: 9 }));
      fs.writeFileSync(`${scenarioFile}.summary.json`, JSON.stringify(counts, null, 1));
    }).pipe(Effect.provide(NodeServices.layer)),
  { timeout: 1_800_000 },
);
