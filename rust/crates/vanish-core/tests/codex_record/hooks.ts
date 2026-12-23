// Capture points for the Codex bridge recordings. vite.config.ts splices calls to these into
// CodexAdapter.ts while it loads; the file on disk stays as it is.
//
// Make them again, with HOME, CODEX_HOME, T3CODE_HOME and TEMP pointing at an empty folder,
// from apps/server:
//   VANISH_CODEX_RECORD=<raw.jsonl> vp test run -c <this folder>/vite.config.ts
//   node <this folder>/post.mjs <raw.jsonl> <this folder>/../fixtures/codex_adapter.jsonl.gz
//
// Lines, in the order things happened; `s` is the app-server session:
//   call/ret      an adapter or session method and what it returned
//   req/res       a request the adapter sent to the app-server and the answer
//   notify        a notification the adapter sent
//   n             a notification from the app-server
//   sreq/sres     a request from the app-server and the adapter's answer
//   ev            a provider adapter event
//   fail          the event stream failed
//   exit          the app-server ended
//   wake          a continuation request
//   limits        usage limits reported to the provider status
//   stop          the host says the user stopped a command
import * as Cause from "effect/Cause";
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Option from "effect/Option";
import * as Queue from "effect/Queue";
import { expect } from "vite-plus/test";

const fs = process.getBuiltinModule("node:fs");
const target = process.env.VANISH_CODEX_RECORD ?? "";

const plain = (value: unknown, depth = 0): any => {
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
    return Object.fromEntries(
      [...value].map(([key, entry]) => [String(key), plain(entry, depth + 1)]),
    );
  }
  if (value instanceof Uint8Array) return { bytes: value.byteLength };
  if (Effect.isEffect(value)) return undefined;
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(value)) {
    const entry = plain((value as Record<string, unknown>)[key], depth + 1);
    if (entry !== undefined) out[key] = entry;
  }
  return out;
};

const errorOf = (cause: Cause.Cause<unknown>) => {
  if (Cause.hasInterruptsOnly(cause)) return { tag: "Interrupted" };
  const error = Option.getOrUndefined(Cause.findErrorOption(cause)) as any;
  if (error === undefined) return { tag: "Defect", message: Cause.pretty(cause).split("\n")[0] };
  return {
    tag: error._tag ?? error.name ?? typeof error,
    message: String(error.message ?? error),
    ...(typeof error.code === "number" ? { code: error.code } : {}),
    ...(typeof error.errorMessage === "string" ? { errorMessage: error.errorMessage } : {}),
    ...(error.detail === undefined ? {} : { detail: String(error.detail) }),
    ...(error.cause?._tag === undefined ? {} : { cause: error.cause._tag }),
  };
};

const outcome = (exit: Exit.Exit<unknown, unknown>) =>
  Exit.isSuccess(exit) ? { ok: plain(exit.value) ?? null } : { err: errorOf(exit.cause) };

const write = (record: Record<string, unknown>) => {
  if (!target) return;
  fs.appendFileSync(
    target,
    `${JSON.stringify({ t: expect.getState().currentTestName ?? "", ...record })}\n`,
  );
};

let sessions = 0;
let sequence = 0;
const queues = new WeakMap<object, number>();
const clientSession = new WeakMap<object, number>();

export const queue = (events: object, client: object) => {
  queues.set(events, clientSession.get(client) ?? 0);
};
const of = (events: object) => queues.get(events) ?? 0;

export const offer = (events: Queue.Queue<any, any>, event: unknown) =>
  Effect.suspend(() => {
    write({ s: of(events), k: "ev", e: plain(event) });
    return Queue.offer(events, event);
  });

export const offerAll = (events: Queue.Queue<any, any>, list: ReadonlyArray<unknown>) => {
  for (const event of list) write({ s: of(events), k: "ev", e: plain(event) });
  return Queue.offerAllUnsafe(events, list);
};

export const fail = (events: Queue.Queue<any, any>, error: any) =>
  Effect.suspend(() => {
    write({ s: of(events), k: "fail", error: errorOf(Cause.fail(error)) });
    return Queue.fail(events, error);
  });

const wrapClient = (client: any, s: number) => {
  const call = (method: string, params: unknown, effect: Effect.Effect<unknown, unknown>) =>
    Effect.suspend(() => {
      const id = ++sequence;
      write({ s, k: "req", id, method, params: plain(params) });
      return effect.pipe(
        Effect.onExit((exit) => Effect.sync(() => write({ s, k: "res", id, ...outcome(exit) }))),
      );
    });
  const notify = (method: string, params: unknown, effect: Effect.Effect<unknown, unknown>) =>
    Effect.suspend(() => {
      write({ s, k: "notify", method, params: plain(params) });
      return effect;
    });
  const served = (method: string, params: unknown, effect: Effect.Effect<unknown, unknown>) =>
    Effect.suspend(() => {
      const id = ++sequence;
      write({ s, k: "sreq", id, method, params: plain(params) });
      return effect.pipe(
        Effect.onExit((exit) => Effect.sync(() => write({ s, k: "sres", id, ...outcome(exit) }))),
      );
    });
  const noted = (method: string, params: unknown, effect: Effect.Effect<unknown, unknown>) =>
    Effect.suspend(() => {
      write({ s, k: "n", method, params: plain(params) });
      return effect;
    });
  const wrapped = {
    ...client,
    raw: {
      ...client.raw,
      request: (m: string, p: unknown) => call(m, p, client.raw.request(m, p)),
      notify: (m: string, p: unknown) => notify(m, p, client.raw.notify(m, p)),
    },
    request: (m: string, p: unknown) => call(m, p, client.request(m, p)),
    notify: (m: string, p: unknown) => notify(m, p, client.notify(m, p)),
    awaitTermination: client.awaitTermination.pipe(
      Effect.tapCause((cause: Cause.Cause<unknown>) =>
        Cause.hasInterruptsOnly(cause)
          ? Effect.void
          : Effect.sync(() => write({ s, k: "exit", error: errorOf(cause) })),
      ),
    ),
    handleServerRequest: (m: string, h: any) =>
      client.handleServerRequest(m, (p: unknown) => served(m, p, h(p))),
    handleServerNotification: (m: string, h: any) =>
      client.handleServerNotification(m, (p: unknown) => noted(m, p, h(p))),
    handleUnknownServerRequest: (h: any) =>
      client.handleUnknownServerRequest((m: string, p: unknown) => served(m, p, h(m, p))),
    handleUnknownServerNotification: (h: any) =>
      client.handleUnknownServerNotification((m: string, p: unknown) => noted(m, p, h(m, p))),
  };
  clientSession.set(wrapped, s);
  return wrapped;
};

const method = (s: () => number, name: string, value: any): any => {
  const run = (args: ReadonlyArray<unknown>, effect: Effect.Effect<unknown, unknown>) =>
    Effect.suspend(() => {
      const id = ++sequence;
      write({ s: s(), k: "call", id, m: name, args: plain(args) });
      return effect.pipe(
        Effect.onExit((exit) => Effect.sync(() => write({ s: s(), k: "ret", id, ...outcome(exit) }))),
      );
    });
  if (Effect.isEffect(value)) return run([], value as Effect.Effect<unknown, unknown>);
  if (typeof value !== "function") return value;
  return (...args: ReadonlyArray<unknown>) => {
    const result = value(...args);
    return Effect.isEffect(result) ? run(args, result as Effect.Effect<unknown, unknown>) : result;
  };
};

export const make = (inner: (options: any) => Effect.Effect<any, any, any>, options: any) => {
  let opened = 0;
  const clientFactory = {
    open: (input: any) =>
      options.clientFactory.open(input).pipe(
        Effect.map((client: any) => {
          opened = ++sessions;
          write({ s: opened, k: "open", input: plain(input), settings: plain(options.settings) });
          return wrapClient(client, opened);
        }),
      ),
  };
  return inner({
    ...options,
    clientFactory,
    ...(options.continuationRequests === undefined
      ? {}
      : {
          continuationRequests: {
            offer: (request: unknown) =>
              Effect.suspend(() => {
                write({ s: opened, k: "wake", request: plain(request) });
                return options.continuationRequests.offer(request);
              }),
          },
        }),
    ...(options.onUsageLimits === undefined
      ? {}
      : {
          onUsageLimits: (...args: ReadonlyArray<unknown>) => {
            write({ s: opened, k: "limits", args: plain(args) });
            return options.onUsageLimits(...args);
          },
        }),
    ...(options.watchCommandStops === undefined
      ? {}
      : {
          watchCommandStops: (watcher: any) =>
            options.watchCommandStops({
              ...watcher,
              onStop: (itemId: string) =>
                Effect.suspend(() => {
                  write({ s: opened, k: "stop", itemId });
                  return watcher.onStop(itemId);
                }),
            }),
        }),
  }).pipe(
    Effect.map((adapter: any) => ({
      ...adapter,
      openSession: (input: unknown) =>
        Effect.suspend(() => {
          const id = ++sequence;
          write({ s: sessions + 1, k: "call", id, m: "openSession", args: [plain(input)] });
          return adapter.openSession(input).pipe(
            Effect.onExit((exit: Exit.Exit<any, unknown>) =>
              Effect.sync(() =>
                write({
                  s: opened,
                  k: "ret",
                  id,
                  ...(Exit.isSuccess(exit)
                    ? { ok: plain(exit.value.providerSession) }
                    : { err: errorOf(exit.cause) }),
                }),
              ),
            ),
            Effect.map((session: any) => {
              const s = opened;
              return Object.fromEntries(
                Object.entries(session).map(([name, value]) => [
                  name,
                  name === "events" ? value : method(() => s, name, value),
                ]),
              );
            }),
          );
        }),
    })),
  );
};
