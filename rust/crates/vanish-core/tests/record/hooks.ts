// Capture points for the recordings. vite.config.ts splices calls to these into the
// server modules while they load; the TypeScript files on disk stay as they are.
import * as Cause from "effect/Cause";
import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Option from "effect/Option";
import * as Stream from "effect/Stream";

const fs = process.getBuiltinModule("node:fs");
const path = process.getBuiltinModule("node:path");
const outDir = process.env.VANISH_RECORD_DIR ?? "";
const MAX_STATE_ROWS = 1500;

// ---------------------------------------------------------------- plain JSON
export const plain = (value: unknown, depth = 0): any => {
  if (value === null || value === undefined) return value;
  switch (typeof value) {
    case "bigint":
      return Number(value);
    case "function":
      return undefined;
    case "object":
      break;
    default:
      return value;
  }
  if (depth > 40) return "[deep]";
  if (DateTime.isDateTime(value)) return DateTime.formatIso(value);
  if (Option.isOption(value)) return Option.isSome(value) ? plain(value.value, depth + 1) : null;
  if (Array.isArray(value)) return value.map((entry) => plain(entry, depth + 1));
  if (value instanceof Set) return [...value].map((entry) => plain(entry, depth + 1));
  if (value instanceof Map) {
    return [...value].map(([key, entry]) => [plain(key, depth + 1), plain(entry, depth + 1)]);
  }
  if (value instanceof Date) return value.toISOString();
  if (value instanceof Uint8Array) return { bytes: value.byteLength };
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(value)) {
    const entry = plain((value as Record<string, unknown>)[key], depth + 1);
    if (entry !== undefined) out[key] = entry;
  }
  return out;
};

const errorOf = (cause: Cause.Cause<unknown>) => {
  if (Cause.hasInterruptsOnly(cause)) return { tag: "Interrupted", message: "" };
  const error = Option.getOrUndefined(Cause.findErrorOption(cause)) as any;
  if (error === undefined) return { tag: "Defect", message: Cause.pretty(cause).split("\n")[0] };
  let inner = error;
  const chain: string[] = [];
  while (inner && chain.length < 6) {
    chain.push(inner._tag ?? inner.name ?? typeof inner);
    inner = inner.cause;
  }
  return { tag: error._tag ?? error.name ?? typeof error, message: String(error.message ?? error), chain };
};

// ---------------------------------------------------------------- raw output
let file: string | undefined;
let testFile = "";
const rowIds = new Map<string, number>();
const seen = new Map<string, number>();
const dbIds = new WeakMap<object, number>();
let dbCount = 0;

const emit = (record: unknown) => {
  if (!outDir) return;
  if (file === undefined) {
    testFile = String((globalThis as any).__vitest_worker__?.filepath ?? "unknown");
    const base = path.basename(testFile).replace(/\.test\.[a-z]+$/, "");
    file = path.join(outDir, `${base}-${process.pid}-${Math.random().toString(36).slice(2, 8)}.jsonl`);
    fs.appendFileSync(file, JSON.stringify({ k: "file", testFile: testFile.replaceAll("\\", "/").replace(/^.*?apps\/server\//, "") }) + "\n");
  }
  fs.appendFileSync(file, JSON.stringify(record) + "\n");
};

/** At most `limit` cases of one shape per test file. */
const want = (signature: string, limit: number) => {
  const count = seen.get(signature) ?? 0;
  seen.set(signature, count + 1);
  return count < limit;
};

const dbId = (sql: object) => {
  let id = dbIds.get(sql);
  if (id === undefined) dbIds.set(sql, (id = ++dbCount));
  return id;
};

const rowId = (table: string, json: string) => {
  const key = table + "\u0000" + json;
  let id = rowIds.get(key);
  if (id === undefined) {
    rowIds.set(key, (id = rowIds.size));
    emit({ k: "row", id, table, row: JSON.parse(json) });
  }
  return id;
};

// ---------------------------------------------------------------- state dump
interface Table {
  readonly name: string;
  readonly payload: boolean;
}
const tables = new WeakMap<object, ReadonlyArray<Table>>();
const STATE_TABLES = /^(orchestration_v2_(projection_|effect_outbox|command_receipts|turn_item_positions)|projection_projects$)/;
const SKIP_TABLES = /(search|fts|_counts$|shell_change)/i;

const dump = Effect.fn("record.dump")(function* (sql: any) {
  let list = tables.get(sql);
  if (list === undefined) {
    const found: Array<{ name: string; sql: string | null }> = yield* sql.unsafe(
      "SELECT name, sql FROM sqlite_master WHERE type = 'table' ORDER BY name",
    );
    emit({ k: "schema", tables: found.map((t) => t.sql).filter(Boolean) });
    list = found
      .filter((t) => STATE_TABLES.test(t.name) && !SKIP_TABLES.test(t.name) && !/VIRTUAL/i.test(t.sql ?? ""))
      .map((t) => ({ name: t.name, payload: /\bpayload_json\b/.test(t.sql ?? "") && !/effect_outbox|command_receipts/.test(t.name) }));
    tables.set(sql, list);
  }
  let total = 0;
  for (const table of list) {
    const [count]: Array<{ n: number }> = yield* sql.unsafe(`SELECT COUNT(*) AS n FROM "${table.name}"`);
    total += count?.n ?? 0;
  }
  if (total > MAX_STATE_ROWS) return { tooLarge: total };
  const rows: number[] = [];
  for (const table of list) {
    const short = table.name.replace(/^orchestration_v2_(projection_)?/, "");
    const found: Array<Record<string, unknown>> = yield* sql.unsafe(
      table.payload ? `SELECT payload_json FROM "${table.name}"` : `SELECT * FROM "${table.name}"`,
    );
    for (const row of found) {
      rows.push(rowId(short, table.payload ? String(row.payload_json) : JSON.stringify(plain(row))));
    }
  }
  return { rows };
});

const dumpSafe = (sql: any) =>
  sql === undefined
    ? Effect.succeed({ missing: true } as const)
    : dump(sql).pipe(
        Effect.catchCause((cause) => Effect.succeed({ failed: errorOf(cause).message } as const)),
      );

// ---------------------------------------------------------------- per-call context
interface Call {
  readonly kind: "decision" | "ingest" | "execute";
  readonly now: number;
  readonly ids: Array<unknown>;
  readonly asked: Array<unknown>;
  readonly dispatched: Array<unknown>;
}
const Current = Context.Reference<Call | undefined>("record/Current", { defaultValue: () => undefined });
const ViaSink = Context.Reference<boolean>("record/ViaSink", { defaultValue: () => false });

const frozen = (base: any, now: number): any =>
  // Monotonic time and sleeping stay the real clock's.
  Object.create(base, {
    currentTimeMillisUnsafe: { value: () => now },
    currentTimeMillis: { value: Effect.succeed(now) },
    currentTimeNanosUnsafe: { value: () => BigInt(now) * 1_000_000n },
    currentTimeNanos: { value: Effect.succeed(BigInt(now) * 1_000_000n) },
    sleep: { value: (duration: any) => base.sleep(duration) },
  });

/** Runs `work` with one clock reading for the whole call, so it is a single input. */
const inCall = <A, E, R>(call: Call, work: Effect.Effect<A, E, R>) =>
  Effect.flatMap(Clock.Clock, (clock) =>
    work.pipe(Effect.provideService(Clock.Clock, frozen(clock, call.now)), Effect.provideService(Current, call)),
  );

const newCall = (kind: Call["kind"]) =>
  Effect.map(Clock.currentTimeMillis, (now): Call => ({ kind, now, ids: [], asked: [], dispatched: [] }));

// ---------------------------------------------------------------- ids
export const ids = (service: any) => {
  const allocate: Record<string, unknown> = {};
  for (const [kind, make] of Object.entries<any>(service.allocate)) {
    allocate[kind] = (input: unknown) =>
      Effect.tap(make(input), (id) =>
        Effect.map(Current, (call) => {
          call?.ids.push({ kind, input: plain(input), id });
        }),
      );
  }
  return { ...service, allocate };
};

// ---------------------------------------------------------------- answers from outside the store
/** Records what a service answered during a decision: capabilities, sessions, settings, projects. */
export const spy = (name: string, service: any, depth = 0): any =>
  new Proxy(service, {
    get(target, property) {
      const value = Reflect.get(target, property, target);
      if (typeof property !== "string") return value;
      const label = `${name}.${property}`;
      const noted = (effect: any, args: unknown[]) =>
        Effect.tap(effect, (result) =>
          Effect.map(Current, (call) => {
            call?.asked.push({ ask: label, args: plain(args), result: plain(result) });
          }),
        ).pipe(
          Effect.map((result: any) =>
            depth === 0 && result && typeof result === "object" && !Array.isArray(result)
              ? wrapResult(label, result)
              : result,
          ),
        );
      if (typeof value === "function") {
        return (...args: unknown[]) => {
          const result = value.apply(target, args);
          return Effect.isEffect(result) ? noted(result, args) : result;
        };
      }
      return Effect.isEffect(value) ? noted(value, []) : value;
    },
  });

/** Adapters and sessions are objects with their own questions to answer. */
const wrapResult = (label: string, result: any) => {
  if (Option.isOption(result)) {
    return Option.map(result, (value: any) => wrapResult(label, value));
  }
  return result && typeof result === "object" && ("getCapabilities" in result || "providerSession" in result)
    ? spy(label, result, 1)
    : result;
};

// ---------------------------------------------------------------- decisions
const sqlOf = new WeakMap<object, any>();
export const sqlFor = (sink: object) => sqlOf.get(sink);
interface Pending {
  readonly call: Call;
  readonly head: Record<string, unknown>;
}
const pending = new Map<string, Pending>();

const writeDecision = (entry: Pending, outcome: Record<string, any>) => {
  const command = entry.head.command as any;
  const signature = [
    "decision",
    command.type,
    outcome.error?.message?.replace(/[0-9a-f-]{8,}|:[^ ]+/g, "") ?? "",
    (outcome.events ?? []).map((e: any) => e.type).join(","),
    (outcome.effects ?? []).map((e: any) => e.request.type).join(","),
  ].join("|");
  if (!want(signature, 25)) return;
  emit({ k: "decision", ...entry.head, ids: entry.call.ids.slice(0, outcome.idCount ?? entry.call.ids.length), asked: entry.call.asked.slice(0, outcome.askedCount ?? entry.call.asked.length), out: outcome });
};

export const begin = Effect.fn("record.begin")(function* (deps: any, command: any) {
  const state = yield* dumpSafe(sqlOf.get(deps.eventSink));
  const call = yield* newCall("decision");
  const settings = yield* deps.serverSettings.getSettings.pipe(
    Effect.map(plain),
    Effect.orElseSucceed(() => null),
  );
  const outer = yield* Current;
  outer?.dispatched.push({ type: command.type, commandId: command.commandId });
  const head = {
    command: plain(command),
    now: call.now,
    state,
    settings,
    managedPolicy: plain(deps.serverSettings.managedPolicy ?? null),
  };
  const entry = { call, head };
  pending.set(command.commandId, entry);
  return entry;
});

export const planning = <E, R>(entry: Pending, command: any, plan: Effect.Effect<any, E, R>) =>
  inCall(entry.call, plan).pipe(
    Effect.onExit((exit) =>
      Effect.sync(() => {
        if (Exit.isSuccess(exit)) {
          const value: any = exit.value;
          if (value.events.length === 0 && value.effects.length === 0) {
            pending.delete(command.commandId);
            writeDecision(entry, { receipt: "accepted", events: [], effects: [] });
          }
          return;
        }
        const error = errorOf(exit.cause);
        const unrecorded = /AboveModeLimit|AboveCeiling|SteerBlockedByQuestion/.test(error.tag);
        if (unrecorded || command.steerFollowUpOfRunId !== undefined) {
          pending.delete(command.commandId);
          writeDecision(entry, { receipt: null, error });
        } else {
          (entry.head as any).thrown = error;
        }
      }),
    ),
  );

export const replayed = <A, E, R>(deps: any, command: any, reply: Effect.Effect<A, E, R>) =>
  Effect.gen(function* () {
    const state = yield* dumpSafe(sqlOf.get(deps.eventSink));
    const call = yield* newCall("decision");
    return yield* reply.pipe(
      Effect.onExit((exit) =>
        Effect.sync(() => {
          writeDecision(
            { call, head: { command: plain(command), now: call.now, state, replay: true } },
            Exit.isSuccess(exit)
              ? { receipt: "replayed", sequence: (exit.value as any).sequence, events: [] }
              : { receipt: "replayed", error: errorOf(exit.cause) },
          );
        }),
      ),
    );
  });

// ---------------------------------------------------------------- commits
const committedBatches = (sql: any, events: ReadonlyArray<any>) => {
  if (events.length === 0) return;
  emit({ k: "batch", db: dbId(sql), events: plain(events) });
};

const origin = () => {
  const stack = new Error().stack ?? "";
  for (const line of stack.split("\n").slice(2)) {
    const match = /apps[\\/]server[\\/]src[\\/]([^:)]+?):\d+/.exec(line);
    if (!match || /EventSink\.ts|tests[\\/]record/.test(match[1]!)) continue;
    const fn = /at (?:async )?([^ (]+)/.exec(line)?.[1] ?? "";
    return { file: match[1]!.replaceAll("\\", "/"), fn };
  }
  return undefined;
};

export const sink = (sql: any, service: any) => {
  const wrapped: any = { ...service };
  // Writes that no command asked for: reactions, turn start, finalization, recovery.
  for (const method of [
    "write",
    "writeWithEffects",
    "writeIfRunCurrent",
    "writeIfProviderThreadOwner",
    "writeIfProviderThreadUnchanged",
    "writeIfTurnItemUnchanged",
    "writeIfSubagentUnchanged",
  ]) {
    wrapped[method] = (input: any) => {
      const from = origin();
      const inner = service[method](input);
      if (!from || /\.test\.ts|testkit|ProviderEventIngestor\.ts/.test(from.file)) return inner;
      return Effect.gen(function* () {
        const signature = ["write", from.file, from.fn, method, input.events.map((e: any) => e.type).join(","), (input.effects ?? []).map((e: any) => e.request.type).join(",")].join("|");
        if (!want(signature, 6)) return yield* inner;
        const state = yield* dumpSafe(sql);
        const call = yield* Effect.map(Current, (current) => current);
        const result: any = yield* inner;
        emit({
          k: "write",
          from,
          method,
          now: yield* Clock.currentTimeMillis,
          state,
          during: call?.kind ?? null,
          events: plain(input.events),
          effects: plain(input.effects ?? []),
          cancelEffects: plain(input.cancelUnsettledEffects),
          guard: plain({
            expected: input.expected,
            runId: input.runId,
            activeAttemptId: input.activeAttemptId,
            expectedStatus: input.expectedStatus,
            expectedLastRunOrdinal: input.expectedLastRunOrdinal,
            providerThreadId: input.providerThreadId,
          }),
          committed: plain(Array.isArray(result) ? result : result.storedEvents),
        });
        return result;
      });
    };
  }
  wrapped.commitCommand = (input: any) =>
    Effect.tap(service.commitCommand(input), (result: any) =>
      Effect.sync(() => {
        const entry = pending.get(input.commandId);
        if (!entry) return;
        pending.delete(input.commandId);
        writeDecision(entry, {
          receipt: result.receipt.status,
          sequence: result.receipt.resultSequence,
          error: result.receipt.error ?? undefined,
          events: plain(input.events),
          stored: plain(result.storedEvents),
          effects: plain(input.effects),
          cancelEffects: plain(input.cancelUnsettledEffects),
          delegatedCompletionOnlyRunId: input.updateDelegatedCompletionOnlyRunId,
        });
      }),
    );
  wrapped.commitRejectedCommand = (input: any) =>
    Effect.tap(service.commitRejectedCommand(input), (receipt: any) =>
      Effect.sync(() => {
        const entry = pending.get(input.commandId);
        if (!entry) return;
        pending.delete(input.commandId);
        writeDecision(entry, {
          receipt: receipt.status,
          sequence: receipt.resultSequence,
          error: { ...(entry.head as any).thrown, message: input.error },
          events: [],
          effects: [],
        });
      }),
    );
  sqlOf.set(wrapped, sql);
  return wrapped;
};

export const committed = (sql: any, events: ReadonlyArray<any>) =>
  Effect.sync(() => committedBatches(sql, events));
export const committedProject = (sql: any, events: ReadonlyArray<any>) =>
  Effect.sync(() => emit({ k: "batch", db: dbId(sql), project: plain(events) }));
export const viaSink = <A, E, R>(effect: Effect.Effect<A, E, R>) => effect.pipe(Effect.provideService(ViaSink, true));

/** Tests that fill the store directly. */
export const projection = (sql: any, service: any) => ({
  ...service,
  apply: (event: any) =>
    Effect.tap(service.apply(event), () =>
      Effect.map(ViaSink, (inSink) => {
        if (!inSink) emit({ k: "batch", db: dbId(sql), apply: plain([event]) });
      }),
    ),
  applyStoredEvents: (events: ReadonlyArray<any>) =>
    Effect.tap(service.applyStoredEvents(events), () =>
      Effect.map(ViaSink, (inSink) => {
        if (!inSink) committedBatches(sql, events);
      }),
    ),
});

// ---------------------------------------------------------------- provider events
export const ingestor = (sql: () => any, service: any) => ({
  ...service,
  ingestNormalized: (input: any) =>
    Effect.gen(function* () {
      const event = input.event;
      const item = event.turnItem ?? event.node ?? event.providerThread ?? event.providerTurn ?? event.runtimeRequest ?? event.subagent ?? event.plan ?? event.message;
      const shape = ["ingest", event.type, item?.type ?? item?.kind ?? "", item?.status ?? event.status ?? "", event.driver].join("|");
      if (!want(shape, 8)) return yield* service.ingestNormalized(input);
      const state = yield* dumpSafe(sql());
      const call = yield* newCall("ingest");
      const head = { k: "ingest", now: call.now, state, input: plain(input) };
      return yield* inCall(call, service.ingestNormalized(input)).pipe(
        Effect.onExit((exit) =>
          Effect.sync(() =>
            emit({
              ...head,
              ids: call.ids,
              out: Exit.isSuccess(exit) ? { stored: plain(exit.value) } : { error: errorOf(exit.cause as any) },
            }),
          ),
        ),
      );
    }),
});

// ---------------------------------------------------------------- outbox and worker
const outboxOps = new WeakMap<object, { last: string }>();

export const outbox = (sql: any, service: any) => {
  const state = { last: "" };
  const snapshot = () =>
    sql
      .unsafe(
        "SELECT effect_id, command_id, thread_id, effect_type, payload_json, status, attempt_count, available_at, lease_owner, last_error FROM orchestration_v2_effect_outbox ORDER BY rowid",
      )
      .pipe(Effect.orElseSucceed(() => []));
  const delegated = () =>
    sql
      .unsafe(
        `SELECT e.effect_id, r.provider_instance_id AS instance,
           json_extract(r.payload_json, '$.modelSelection.model') AS model, r.status,
           json_extract(m.payload_json, '$.createdBy') AS created_by,
           json_extract(t.payload_json, '$.lineage.relationshipToParent') AS relationship,
           json_extract(t.payload_json, '$.delegatedFrom') IS NOT NULL AS delegated
         FROM orchestration_v2_effect_outbox e
         JOIN orchestration_v2_projection_runs r ON r.run_id = json_extract(e.payload_json, '$.runId')
         JOIN orchestration_v2_projection_threads t ON t.thread_id = r.thread_id
         LEFT JOIN orchestration_v2_projection_messages m ON m.message_id = json_extract(r.payload_json, '$.userMessageId')
         WHERE e.effect_type IN ('provider-turn.start','provider-turn.restart') AND e.status IN ('pending','running')`,
      )
      .pipe(Effect.orElseSucceed(() => []));
  const op = (name: string, args: unknown, extra: Effect.Effect<Record<string, unknown>> = Effect.succeed({})) =>
    (result: unknown) =>
      Effect.gen(function* () {
        const rows: any[] = yield* snapshot();
        const table = rows.map((row) => rowId("effect_outbox", JSON.stringify(plain(row))));
        const key = `${name}|${JSON.stringify(plain(args))}|${table.join()}`;
        // Idle claims repeat without telling anything new.
        if (name === "claimNext" && state.last === key) return;
        state.last = key;
        emit({
          k: "outbox",
          db: dbId(sql),
          op: name,
          now: yield* Clock.currentTimeMillis,
          args: plain(args),
          result: plain(result),
          rows: table,
          ...(yield* extra),
        });
      });
  const wrapped: any = { ...service };
  for (const name of ["enqueue", "cancelUnsettled", "claimNext", "succeed", "retry", "fail", "setResendWaiting", "nextClaimableAt"]) {
    wrapped[name] = (args: any) =>
      Effect.tap(
        service[name](args),
        op(
          name,
          args,
          name === "claimNext" || name === "nextClaimableAt"
            ? Effect.map(delegated(), (turns) => ({ turns }))
            : undefined,
        ),
      );
  }
  wrapped.reconcileAfterProcessLoss = Effect.tap(service.reconcileAfterProcessLoss, op("reconcileAfterProcessLoss", {}));
  wrapped.pruneSettled = Effect.tap(service.pruneSettled, op("pruneSettled", {}));
  outboxOps.set(sql, state);
  return wrapped;
};

export const executor = (service: any) => ({
  ...service,
  execute: (effect: any, options?: any) =>
    Effect.gen(function* () {
      const call = yield* newCall("execute");
      const started = call.now;
      return yield* service.execute(effect, options).pipe(
        Effect.provideService(Current, call),
        Effect.onExit((exit) =>
          Effect.sync(() =>
            emit({
              k: "execute",
              effect: plain(effect),
              willRetry: options?.willRetry ?? false,
              now: started,
              outcome: Exit.isSuccess(exit) ? { ok: true } : { error: errorOf(exit.cause as any) },
              commands: call.dispatched,
            }),
          ),
        ),
      );
    }),
});

export const unusedStream = Stream.empty;
