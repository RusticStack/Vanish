// Writes ../fixtures/recovery.jsonl.gz: what the TypeScript recovery does with each state of
// states.ts. See README.md.
import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import { it } from "@effect/vitest";
import * as Contracts from "@t3tools/contracts";
import * as IdAllocator from "@t3tools/provider-core/server/IdAllocator";
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Schema from "effect/Schema";
import * as Stream from "effect/Stream";
import * as SqlClient from "effect/sql/SqlClient";
import * as TestClock from "effect/testing/TestClock";
import * as EffectOutbox from "server/orchestration-v2/EffectOutbox.ts";
import * as EventSink from "server/orchestration-v2/EventSink.ts";
import * as EventStore from "server/orchestration-v2/EventStore.ts";
import * as ProjectionStore from "server/orchestration-v2/ProjectionStore.ts";
import * as Recovery from "server/orchestration-v2/ProviderRuntimeRecoveryService.ts";
import { continueRestartedRun } from "server/orchestration-v2/RestartContinuation.ts";
import * as ThreadManagementService from "server/orchestration-v2/ThreadManagementService.ts";
import * as SqlitePersistence from "server/persistence/Sqlite.ts";
import * as ServerSettings from "server/serverSettings.ts";
import { cases, START } from "./states.ts";

const fs = process.getBuiltinModule("node:fs");
const zlib = process.getBuiltinModule("node:zlib");

const stores = EventSink.layer.pipe(
  Layer.provideMerge(
    Layer.mergeAll(
      EventStore.layer,
      ProjectionStore.layer.pipe(Layer.provide(NodeCrypto.layerDigest)),
      EffectOutbox.layer,
      IdAllocator.layer,
    ).pipe(Layer.provideMerge(SqlitePersistence.layerMemory)),
  ),
);
const layerFor = (settings: any) =>
  Recovery.layer.pipe(
    Layer.provideMerge(stores),
    Layer.provideMerge(ServerSettings.layerTest(settings)),
    Layer.provide(NodeCrypto.layerSecureRandom),
  );

const C = Contracts as any;
const decodeEvent = Schema.decodeUnknownSync(C.OrchestrationV2DomainEventJson) as (raw: unknown) => any;
const encodeEvent = Schema.encodeUnknownSync(C.OrchestrationV2DomainEventJson) as (event: unknown) => any;

const run = (entry: any) =>
  Effect.gen(function* () {
    yield* TestClock.setTime(START);
    const sink = yield* EventSink.EventSinkV2;
    const store = yield* EventStore.EventStoreV2;
    const outbox = yield* EffectOutbox.EffectOutboxV2;
    const projections = yield* ProjectionStore.ProjectionStoreV2;
    const recovery = yield* Recovery.ProviderRuntimeRecoveryService;
    const sql = yield* SqlClient.SqlClient;
    yield* sink.write({ events: entry.events.map(decodeEvent) });
    for (const { status, attemptCount, createdAt, ...effect } of entry.effects) {
      yield* outbox.enqueue([effect as any]);
      yield* sql`UPDATE orchestration_v2_effect_outbox SET status = ${status}, attempt_count = ${attemptCount},
        created_at = ${createdAt} WHERE effect_id = ${effect.id}`;
    }
    const dispatched: any[] = [];
    const threads = {
      getThreadRecords: projections.getThreadRecords,
      dispatch: (command: any) =>
        Effect.sync(() => {
          dispatched.push(command);
          return { storedEvents: [], replayed: false };
        }),
      recoverDelegatedTask: () => Effect.void,
    };
    let sequence = yield* store.latestSequence();
    const steps: any[] = [];
    for (const step of entry.steps) {
      yield* TestClock.adjust(`${step.wait ?? 1000} millis` as any);
      let result: any = null;
      if (step.do === "startup") result = yield* recovery.recover;
      else if (step.do === "shutdown") result = yield* recovery.reconcile("shutdown");
      else if (step.do === "prepare") yield* recovery.prepareForShutdown;
      else if (step.do === "claim")
        result = Option.match(yield* outbox.claimNext({ workerId: "w", lane: "turns" }), {
          onNone: () => null,
          onSome: (effect: any) => effect.id,
        });
      else if (step.do === "continue") {
        const pending = yield* sql<any>`SELECT payload_json, thread_id FROM orchestration_v2_effect_outbox
          WHERE effect_type = 'provider-runtime.continue' AND status = 'pending' ORDER BY effect_id`;
        for (const row of pending) {
          const request = JSON.parse(row.payload_json);
          yield* continueRestartedRun({ ...request, threadId: row.thread_id }).pipe(
            Effect.provideService(ThreadManagementService.ThreadManagementService, threads as any),
          );
        }
        // A second time is what a restart in the middle of the effect does.
        result = dispatched.splice(0);
      }
      const stored = yield* store.read({ afterSequence: sequence } as any).pipe(Stream.runCollect);
      const events = [...stored].filter((row: any) => row.sequence > sequence);
      sequence = yield* store.latestSequence();
      const effects = yield* sql<any>`SELECT * FROM orchestration_v2_effect_outbox ORDER BY effect_id`;
      steps.push({
        ...step,
        now: DateTime.toEpochMillis(yield* DateTime.now),
        result,
        events: events.map((row: any) => encodeEvent(row.event)),
        effects: effects.map((row: any) => ({
          id: row.effect_id,
          commandId: row.command_id,
          threadId: row.thread_id,
          request: JSON.parse(row.payload_json),
          status: row.status,
          attemptCount: row.attempt_count,
          lastError: row.last_error,
        })),
        unfinished: yield* projections.getRecoveryThreadIds("runtime"),
      });
    }
    return { k: "case", name: entry.name, settings: entry.settings, start: START, events: entry.events, effects: entry.effects, steps };
  }).pipe(Effect.provide(layerFor(entry.settings)));

it.effect("records the recovery of every state", () =>
  Effect.gen(function* () {
    const lines: string[] = [];
    const failed: string[] = [];
    for (const entry of cases) {
      yield* run(entry).pipe(
        Effect.scoped,
        Effect.map((result) => lines.push(JSON.stringify(result))),
        Effect.catchCause((cause) => Effect.sync(() => failed.push(`${entry.name}: ${String(cause).slice(0, 700)}`))),
      );
    }
    fs.writeFileSync(process.env.VANISH_RECOVERY_OUT!, zlib.gzipSync(lines.join("\n") + "\n", { level: 9 }));
    if (failed.length > 0) throw new Error(`${failed.length} of ${cases.length} failed:\n${failed.slice(0, 12).join("\n")}`);
  }),
);
