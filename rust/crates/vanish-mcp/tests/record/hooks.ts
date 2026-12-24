// Capture points for calls.record.ts, spliced in by vite.config.mts while the server's modules load.
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Cause from "effect/Cause";
import * as Option from "effect/Option";

type Entry = Record<string, any>;
/** What happened since the last `take`. */
let entries: Entry[] = [];
const open: Entry[] = [];

export const take = () => {
  const taken = entries;
  entries = [];
  return taken;
};

export const plain = (value: any, depth = 0): any => {
  if (value === null || value === undefined) return value;
  if (typeof value === "bigint") return Number(value);
  if (typeof value === "function") return undefined;
  if (typeof value !== "object" || depth > 40) return value;
  if (DateTime.isDateTime(value)) return DateTime.formatIso(value);
  if (Option.isOption(value)) return Option.isSome(value) ? plain(value.value, depth + 1) : null;
  if (Array.isArray(value)) return value.map((entry) => plain(entry, depth + 1));
  const out: Entry = {};
  for (const key of Object.keys(value)) {
    const entry = plain(value[key], depth + 1);
    if (entry !== undefined) out[key] = entry;
  }
  return out;
};

const failure = (cause: Cause.Cause<unknown>) => {
  const error: any = Option.getOrUndefined(Cause.findErrorOption(cause));
  return error === undefined
    ? { tag: "Defect", message: Cause.pretty(cause) }
    : { ...plain(error), tag: error._tag, message: String(error.message ?? error) };
};

const around = (entry: Entry, work: Effect.Effect<any, any, any>, answer: (value: any) => any) =>
  Effect.suspend(() => {
    (open.at(-1)?.inner ?? entries).push(entry);
    open.push(entry);
    return work.pipe(
      Effect.onExit((exit) =>
        Effect.sync(() => {
          open.splice(open.indexOf(entry), 1);
          if (Exit.isSuccess(exit)) entry.answer = answer(exit.value);
          else entry.error = failure(exit.cause);
        }),
      ),
    );
  });

export const dispatch = (limits: any, run: (command: any) => Effect.Effect<any, any, any>) =>
  (command: any) =>
    Effect.flatMap(limits, (limit: any) =>
      around(
        {
          k: "dispatch",
          command: plain(command),
          ...(limit === undefined
            ? {}
            : { limit: { runtimeMode: limit.runtimeMode, interactionMode: limit.interactionMode } }),
          inner: [],
        },
        run(command),
        (result) => ({ sequence: result.sequence, events: result.storedEvents.length }),
      ),
    );

export const batch = (events: any) =>
  Effect.sync(() => {
    (open.at(-1)?.inner ?? entries).push({ k: "events", events: plain(events) });
  });

export const launch = (service: any) => ({
  ...service,
  launch: (input: any) =>
    around({ k: "launch", input: plain(input), inner: [] }, service.launch(input), (result) => ({
      threadId: result.threadId,
      resumed: result.resumed,
    })),
  prepareRun: (input: any) =>
    around({ k: "prepareRun", input: plain(input), inner: [] }, service.prepareRun(input), () => null),
  checkWorktreeBase: (input: any) =>
    around(
      { k: "checkWorktreeBase", input: plain(input), inner: [] },
      service.checkWorktreeBase(input),
      () => null,
    ),
});
