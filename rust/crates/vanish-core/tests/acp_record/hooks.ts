// Capture points for the Antigravity bridge recordings. vite.config.ts splices calls to these
// into the ACP adapter and the Antigravity tests while they load; the files on disk stay as they
// are.
//
// Make them again, with HOME, T3CODE_HOME and TEMP pointing at an empty folder, from apps/server:
//   VANISH_ACP_RECORD=<raw.jsonl> vp test run -c <this folder>/vite.config.ts
//   node <this folder>/post.mjs <raw.jsonl> <this folder>/../fixtures/acp_adapter.jsonl.gz
//
// Lines, in the order things happened; `s` is the provider session, `at` the test's clock in ms:
//   call/ret      an adapter or session method and what it returned
//   open          the adapter starts an agent process, `p`
//   req/res       something the adapter asked the agent for and the answer
//   n             a session update of the agent, as it came over the wire
//   sreq/sres     a request of the agent and the adapter's answer
//   ev            a provider adapter event
//   exit          the agent's process ended
//   wake          a continuation request
import * as Cause from "effect/Cause";
import * as Clock from "effect/Clock";
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Option from "effect/Option";
import * as Queue from "effect/Queue";
import { expect } from "vite-plus/test";

const fs = process.getBuiltinModule("node:fs");
const target = process.env.VANISH_ACP_RECORD ?? "";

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

const note = (record: Record<string, unknown>) =>
  Effect.map(Clock.currentTimeMillis, (at) => {
    if (!target) return;
    fs.appendFileSync(
      target,
      `${JSON.stringify({ t: expect.getState().currentTestName ?? "", at, ...record })}\n`,
    );
  });

let sessions = 0;
let processes = 0;
let sequence = 0;
/** The session whose event queue this is. */
const queues = new WeakMap<object, number>();
/** What the agent sent before the runtime cut it to size. */
const originals = new WeakMap<object, unknown>();

export const normalized = (given: any, result: any) => {
  if (result?.update !== undefined) originals.set(result.update, given.update);
  return result;
};

export const offer = (events: Queue.Queue<any, any>, event: unknown) =>
  Effect.suspend(() => {
    if (!queues.has(events)) queues.set(events, sessions);
    return Effect.andThen(
      note({ s: queues.get(events), k: "ev", e: plain(event) }),
      Queue.offer(events, event),
    );
  });

const wrapRuntime = (runtime: any, s: number, p: number) => {
  const asked = (m: string, args: ReadonlyArray<unknown>, effect: Effect.Effect<any, any, any>) =>
    Effect.suspend(() => {
      const id = ++sequence;
      return note({ s, p, k: "req", id, m, args: plain(args) }).pipe(
        Effect.andThen(effect),
        Effect.onExit((exit) => note({ s, p, k: "res", id, ...outcome(exit) })),
      );
    });
  const wrapped: Record<string, unknown> = { ...runtime };
  for (const name of [
    "start",
    "newSession",
    "loadSession",
    "resumeSession",
    "forkSession",
    "closeSession",
    "setMode",
    "setSessionModel",
    "setConfigOption",
    "setModel",
    "request",
    "notify",
  ]) {
    wrapped[name] = (...args: ReadonlyArray<unknown>) => asked(name, args, runtime[name](...args));
  }
  wrapped.prompt = (payload: unknown, options: unknown) =>
    asked("prompt", [payload], runtime.prompt(payload, options));
  wrapped.cancel = asked("cancel", [], runtime.cancel);
  for (const [name, method] of [
    ["handleRequestPermission", "session/request_permission"],
    ["handleElicitation", "elicitation/create"],
    ["handleReadTextFile", "fs/read_text_file"],
  ] as const) {
    wrapped[name] = (handler: any) =>
      runtime[name]((request: unknown, context: unknown) =>
        Effect.suspend(() => {
          const id = ++sequence;
          return note({ s, p, k: "sreq", id, m: method, params: plain(request) }).pipe(
            Effect.andThen(handler(request, context)),
            Effect.onExit((exit) =>
              note({ s, p, k: "sres", id, ...outcome(exit as Exit.Exit<unknown, unknown>) }),
            ),
          );
        }),
      );
  }
  wrapped.handleSessionUpdate = (handler: any) =>
    runtime.handleSessionUpdate((notification: any) =>
      Effect.andThen(
        note({
          s,
          p,
          k: "n",
          params: plain({
            ...notification,
            update: originals.get(notification.update) ?? notification.update,
          }),
        }),
        handler(notification),
      ),
    );
  return wrapped;
};

const method = (s: number, name: string, value: any): any => {
  const run = (args: ReadonlyArray<unknown>, effect: Effect.Effect<unknown, unknown>) =>
    Effect.suspend(() => {
      const id = ++sequence;
      return note({ s, k: "call", id, m: name, args: plain(args) }).pipe(
        Effect.andThen(effect),
        Effect.onExit((exit) => note({ s, k: "ret", id, ...outcome(exit) })),
      );
    });
  if (Effect.isEffect(value)) return run([], value as Effect.Effect<unknown, unknown>);
  if (typeof value !== "function") return value;
  return (...args: ReadonlyArray<unknown>) => {
    const result = value(...args);
    return Effect.isEffect(result) ? run(args, result as Effect.Effect<unknown, unknown>) : result;
  };
};

export const make = (inner: (options: any) => Effect.Effect<any, any, any>, options: any) =>
  inner({
    ...options,
    flavor: {
      ...options.flavor,
      makeRuntime: (input: any) =>
        Effect.suspend(() => {
          const s = sessions;
          const p = ++processes;
          return note({ s, p, k: "open", input: plain(input) }).pipe(
            Effect.andThen(
              options.flavor.makeRuntime({
                ...input,
                onTermination: (error: unknown) =>
                  Effect.andThen(
                    note({ s, p, k: "exit", error: errorOf(Cause.fail(error)) }),
                    input.onTermination(error),
                  ),
              }),
            ),
            Effect.map((runtime: any) => wrapRuntime(runtime, s, p)),
          );
        }),
    },
    ...(options.continuationRequests === undefined
      ? {}
      : {
          continuationRequests: {
            offer: (request: unknown) =>
              Effect.suspend(() =>
                Effect.andThen(
                  note({ s: sessions, k: "wake", request: plain(request) }),
                  options.continuationRequests.offer(request),
                ),
              ),
          },
        }),
  }).pipe(
    Effect.map((adapter: any) => ({
      ...adapter,
      openSession: (input: unknown) =>
        Effect.suspend(() => {
          const id = ++sequence;
          const s = ++sessions;
          return note({
            s,
            k: "call",
            id,
            m: "openSession",
            instance: adapter.instanceId,
            args: [plain(input)],
          }).pipe(
            Effect.andThen(adapter.openSession(input)),
            Effect.onExit((exit: Exit.Exit<any, unknown>) =>
              note({
                s,
                k: "ret",
                id,
                ...(Exit.isSuccess(exit)
                  ? { ok: plain(exit.value.providerSession) }
                  : { err: errorOf(exit.cause) }),
              }),
            ),
            Effect.map((session: any) =>
              Object.fromEntries(
                Object.entries(session).map(([name, value]) => [
                  name,
                  name === "events" ? value : method(s, name, value),
                ]),
              ),
            ),
          );
        }),
    })),
  );
