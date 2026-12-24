// Writes ../fixtures/launches.jsonl.gz: what the TypeScript DelegateLaunches does in random but
// repeatable sequences of starts, limits, account changes and waits. See README.md.
import { it } from "@effect/vitest";
import {
  applyUsageLimitsUpdate,
  makeUnavailableUsageLimits,
  makeUsageLimits,
  resolveUsageLimitsAfterProbe,
  usageProbeTime,
  usageReports,
} from "@t3tools/provider-core/server/usageLimits";
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as Layer from "effect/Layer";
import * as PubSub from "effect/PubSub";
import * as Stream from "effect/Stream";
import * as TestClock from "effect/testing/TestClock";
import * as DelegateLaunches from "server/orchestration-v2/DelegateLaunches.ts";
import * as ProviderInstanceRegistry from "server/provider/ProviderInstanceRegistry.ts";
import * as ProviderRegistry from "server/provider/ProviderRegistry.ts";

const fs = process.getBuiltinModule("node:fs");
const zlib = process.getBuiltinModule("node:zlib");
const START = Date.parse("2026-01-05T10:00:00.000Z");
const CASES = 400;
const STEPS = 60;
const MINUTE = 60_000;

function random(seed: number) {
  let state = seed * 2654435761 + 1;
  const next = () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const pick = <T,>(list: readonly T[]): T => list[Math.floor(next() * list.length)]!;
  return { next, pick, chance: (p: number) => next() < p };
}

const CLAUDE = {
  driver: "claudeAgent",
  models: [
    { slug: "claude-opus-4-5", aliases: ["opus"] },
    { slug: "claude-sonnet-4-5", aliases: ["sonnet"] },
  ],
  names: ["opus", "claude-opus-4-5", "sonnet"],
  windows: ["five_hour", "seven_day", "seven_day_opus", "monthly_spend"],
  auths: [
    { status: "authenticated", type: "max", email: "a@example.com" },
    { status: "authenticated", type: "max", email: "a@example.com" },
    { status: "authenticated", type: "max", email: "b@example.com" },
    { status: "authenticated", type: "apiKey" },
    { status: "unauthenticated" },
  ],
};
const CODEX = {
  driver: "codex",
  models: [{ slug: "gpt-5.2-codex" }],
  names: ["gpt-5.2-codex"],
  windows: ["primary", "secondary", "individual"],
  auths: [
    { status: "authenticated", type: "chatgpt", email: "a@example.com", workspaceId: "w1" },
    { status: "authenticated", type: "chatgpt", email: "a@example.com", workspaceId: "w1" },
    { status: "authenticated", type: "chatgpt", email: "a@example.com" },
    { status: "authenticated", type: "chatgpt", email: "a@example.com", workspaceId: "w2" },
    { status: "authenticated", type: "apiKey" },
  ],
};
const INSTANCES = [
  { id: "claude-a", signIn: "claude", ...CLAUDE },
  { id: "claude-b", signIn: "claude", ...CLAUDE },
  { id: "codex-a", signIn: "codex", ...CODEX },
  { id: "codex-b", signIn: undefined, ...CODEX },
] as const;

const run = (seed: number) =>
  Effect.gen(function* () {
    const rng = random(seed);
    yield* TestClock.setTime(START);
    let now = START;
    const iso = (at: number) => new Date(at).toISOString();
    const providers = new Map<string, any>();
    const awaiting = new Map<string, boolean>();
    for (const { id, driver, models, auths } of INSTANCES)
      providers.set(id, {
        instanceId: id,
        driver,
        auth: rng.chance(0.2) ? { status: "unknown" } : auths[0],
        checkedAt: iso(START - MINUTE),
        models,
      });
    const instances = INSTANCES.map((entry) => ({
      instanceId: entry.id,
      driverKind: entry.driver,
      ...(entry.signIn && { auth: { credentialBinding: { owner: "provider", key: entry.signIn } } }),
      snapshot: {
        getSnapshot: Effect.sync(() => providers.get(entry.id)),
        isAwaitingFirstCheck: Effect.sync(() => awaiting.get(entry.id) === true),
      },
    }));
    const changes = yield* PubSub.unbounded<any>();
    const list = () => [...providers.values()];
    const facts = (id: string) => {
      const provider = providers.get(id);
      const reports = usageReports(provider);
      // checkedAt() of DelegateLaunches, once for the instance.
      const at = Math.max(
        ...reports.map((report: any) => {
          const probe = report.partial ? 0 : Date.parse(usageProbeTime(report, "workspace") ?? "") || 0;
          return report.driver === "codex" && report.auth.workspaceId && report.usageLimits
            ? probe
            : Math.max(Date.parse(report.checkedAt), probe);
        }),
      );
      return {
        id,
        driver: provider.driver,
        signIn: INSTANCES.find((entry) => entry.id === id)!.signIn ?? null,
        checked: awaiting.get(id) !== true,
        auth: provider.auth,
        models: provider.models,
        loginCheckedAt: iso(at),
        usage: reports
          .filter((report: any) => report.usageLimits)
          .map((report: any) => ({ limits: report.usageLimits, partial: report.partial === true })),
      };
    };
    const layer = DelegateLaunches.layer.pipe(
      Layer.provide(
        Layer.succeed(ProviderInstanceRegistry.ProviderInstanceRegistry, {
          getInstance: (id: string) => Effect.succeed(instances.find((i) => i.instanceId === id)),
          listInstances: Effect.succeed(instances),
        } as any),
      ),
      Layer.provide(
        Layer.succeed(ProviderRegistry.ProviderRegistry, {
          getProviders: Effect.sync(list),
          streamChanges: Stream.fromPubSub(changes),
        } as any),
      ),
    );
    return yield* Effect.gen(function* () {
      const launches: any = yield* DelegateLaunches.DelegateLaunches;
      const scope = yield* Effect.scope;
      const settle = Effect.gen(function* () {
        for (let i = 0; i < 40; i++) yield* Effect.yieldNow;
      });
      yield* settle;
      interface Start {
        state: "waiting" | "granted" | "starting" | "accepted";
        admission?: any;
        fiber: any;
        retry?: any;
      }
      const starts = new Map<string, Start>();
      const capacity = rng.pick([1, 2, 3, 19]);
      const slot = { capacity, release: Effect.void };
      const timedRetries = new Map<string, number>();
      const initial = INSTANCES.map(({ id }) => facts(id));
      const steps: any[] = [];
      let attempts = 0;
      let items = 0;
      let lastItem: any;

      const does: Record<string, () => Effect.Effect<any, any, any>> = {
        advance: () => {
          const ms = rng.pick([1, 90, 500, 1000, 1999, 2000, 5000, 10_000, 30_000, 60_000, 5 * MINUTE, 17 * MINUTE]);
          now += ms;
          return TestClock.adjust(ms as any).pipe(Effect.as({ ms }));
        },
        acquire: () => {
          const id = `a${++attempts}`;
          const entry = rng.pick(INSTANCES);
          const input = {
            id,
            instance: entry.id,
            parent: rng.pick(["p1", "p2", "p3"]),
            model: rng.pick(entry.names),
            checkout: rng.chance(0.3) ? rng.pick(["w1", "w2"]) : null,
          };
          const start: Start = { state: "waiting", fiber: undefined };
          starts.set(id, start);
          return Effect.gen(function* () {
            start.fiber = yield* Effect.scoped(
              Effect.gen(function* () {
                start.admission = yield* launches.acquire(
                  input.instance, input.parent, id, slot, input.model, input.checkout ?? undefined,
                );
                start.state = "granted";
                return yield* Effect.never;
              }),
            ).pipe(Effect.forkIn(scope));
            return input;
          });
        },
        observe: () => {
          const entry = rng.pick(INSTANCES);
          const kind = rng.pick(["retry", "retry", "after-retry", "limit", "limit", "dated", "overloaded", "other", "completed", "cooldown", "message"]);
          const reset = iso(now + rng.pick([-1, 1, 3, 8, 30]) * MINUTE);
          const item: any = {
            type: "error",
            id: `item${++items}`,
            threadId: "t", runId: null, nodeId: null, providerThreadId: rng.chance(0.7) ? "pt" : null,
            providerTurnId: null, nativeItemRef: null, parentItemId: null, ordinal: items, title: null,
            startedAt: iso(now), completedAt: null, updatedAt: iso(now), status: "failed",
            failure: { class: "provider_error", message: "failed", code: null, retryable: null },
          };
          let modelCooldown: any;
          if (kind === "retry") {
            item.status = "running";
            item.failure.code = "429";
            item.retry = { attempt: rng.pick([1, 2]), maxAttempts: null, retryDelayMs: rng.pick([null, 1000, 10_000, 60_000]) };
          } else if (kind === "after-retry" && lastItem?.retry) {
            Object.assign(item, lastItem, { id: rng.chance(0.5) ? lastItem.id : item.id, status: "failed", updatedAt: iso(now) });
          } else if (kind === "limit" || kind === "dated") {
            item.failure.class = "usage_limit";
            if (kind === "dated") item.failure.resetAt = reset;
          } else if (kind === "overloaded") item.failure.code = "overloaded";
          else if (kind === "message") item.failure.message = "exceeded retry limit, last status: 429 Too Many Requests";
          else if (kind === "completed") item.status = "completed";
          else if (kind === "cooldown") {
            item.failure.class = "usage_limit";
            modelCooldown = {
              resetAt: rng.chance(0.8) ? reset : null,
              ...(entry.driver === "claudeAgent" && rng.chance(0.5) && { windowId: "seven_day_opus" }),
              ...(rng.chance(0.4) && { accountResetAt: rng.pick([null, iso(now + 4 * MINUTE)]) }),
            };
          }
          lastItem = item;
          const model = rng.pick(entry.names);
          const loginCurrent = rng.pick([null, null, null, true, false]);
          const rateLimited = rng.chance(0.1);
          return launches
            .observe(
              entry.id,
              { ...item, startedAt: DateTime.makeUnsafe(item.startedAt), updatedAt: DateTime.makeUnsafe(item.updatedAt) },
              {
                timedRetries,
                model,
                rateLimited,
                isUsageLoginCurrent: loginCurrent === null ? undefined : () => loginCurrent,
                modelCooldown: modelCooldown && { ...modelCooldown, model },
              },
            )
            .pipe(Effect.as({ instance: entry.id, item, model, rateLimited, loginCurrent, modelCooldown: modelCooldown ?? null }));
        },
        persisted: () => {
          const { id, names } = rng.pick(INSTANCES);
          if (rng.chance(0.3)) awaiting.set(id, true);
          const limit = {
            resetAt: rng.chance(0.8) ? iso(now + rng.pick([2, 10, 60]) * MINUTE) : null,
            updatedAt: iso(now - rng.pick([1, 30]) * MINUTE),
            model: rng.pick(names),
          };
          const known = facts(id);
          return launches
            .observe(id, { ...limit, updatedAt: DateTime.makeUnsafe(limit.updatedAt) })
            .pipe(Effect.as({ instance: id, limit, facts: known }));
        },
        provider: () => {
          const entry = rng.pick(INSTANCES);
          const previous = providers.get(entry.id);
          const window = (id: string) => ({
            id, kind: "other" as const, label: id,
            usedPercent: rng.pick([40, 100]),
            ...(rng.chance(0.85) && { resetsAt: iso(now + rng.pick([1, 3, 8, 30]) * MINUTE) }),
          });
          const kind = rng.pick(["probe", "probe", "stream", "stream", "failed"]);
          const checkedAt = iso(now);
          let provider = { ...previous };
          if (kind === "stream") {
            provider.usageLimits = applyUsageLimitsUpdate({
              previous: previous.usageLimits,
              update: { windows: [window(rng.pick(entry.windows))] },
              checkedAt,
            } as any);
          } else {
            const probed =
              kind === "failed"
                ? makeUnavailableUsageLimits({ checkedAt, reason: "probeFailed" })
                : rng.chance(0.1)
                  ? makeUnavailableUsageLimits({ checkedAt, reason: "unsupported" })
                  : makeUsageLimits({ checkedAt, windows: entry.windows.filter(() => rng.chance(0.7)).map(window) as any });
            provider = {
              ...previous,
              checkedAt,
              auth: kind === "failed" ? { status: "unknown" } : rng.chance(0.6) && previous.auth.type ? previous.auth : rng.pick(entry.auths),
              usageLimits: resolveUsageLimitsAfterProbe({ published: previous.usageLimits, probed }),
            };
          }
          providers.set(entry.id, provider);
          return PubSub.publish(changes, list()).pipe(Effect.as({ facts: facts(entry.id) }));
        },
        checked: () => {
          const ids = [...awaiting.keys()];
          awaiting.clear();
          return PubSub.publish(changes, list()).pipe(Effect.as({ facts: ids.map(facts) }));
        },
      };
      const of = (...states: string[]) => [...starts].filter(([, start]) => states.includes(start.state));
      const onStart = (name: string, id: string) =>
        Effect.gen(function* () {
          const start = starts.get(id)!;
          if (name === "valid") {
            const valid = yield* start.admission.valid;
            start.state = valid ? "starting" : "granted";
            return { id, valid };
          }
          if (name === "retry") {
            start.state = "waiting";
            start.retry = yield* start.admission.retry.pipe(
              Effect.tap(() => Effect.sync(() => { start.state = "granted"; })),
              Effect.forkIn(scope),
            );
            return { id };
          }
          if (name === "accepted") {
            yield* launches.accepted(id);
            start.state = "accepted";
            return { id };
          }
          if (name === "finish") {
            const succeeded = rng.chance(0.7);
            yield* launches.finish(id, succeeded);
            starts.delete(id);
            yield* Fiber.interrupt(start.fiber);
            return { id, succeeded };
          }
          starts.delete(id);
          if (start.retry) yield* Fiber.interrupt(start.retry);
          yield* Fiber.interrupt(start.fiber);
          return { id };
        });

      const persisted = rng.pick([0, 0, 1, 2]);
      for (let index = 0; index < STEPS; index++) {
        let name = index < persisted ? "persisted" : index === persisted ? "checked"
          : rng.pick(["advance", "advance", "acquire", "acquire", "observe", "provider", "start", "start", "start", "start"]);
        let input: any;
        if (name === "start") {
          const [id, start] = starts.size ? rng.pick([...starts]) : ["", undefined];
          if (!start) continue;
          name = {
            waiting: rng.chance(0.15) ? "release" : "",
            granted: rng.pick(["valid", "valid", "valid", "retry", "release"]),
            starting: rng.pick(["accepted", "accepted", "valid", "release", "finish"]),
            accepted: rng.pick(["finish", "release"]),
          }[start.state];
          if (!name) continue;
          input = yield* onStart(name, id);
        } else input = yield* does[name]!();
        yield* settle;
        const blocks = yield* launches.quotaBlocks;
        steps.push({ do: name, ...input, granted: of("granted", "starting", "accepted").map(([id]) => id), blocks });
      }
      return { k: "case", name: `seed ${seed}`, start: START, capacity, providers: initial, steps };
    }).pipe(Effect.provide(layer));
  }).pipe(Effect.scoped);

it.effect("records the starts of delegated turns", () =>
  Effect.gen(function* () {
    const lines: string[] = [];
    for (let seed = 1; seed <= CASES; seed++) lines.push(JSON.stringify(yield* run(seed)));
    fs.writeFileSync(process.env.VANISH_LAUNCHES_OUT!, zlib.gzipSync(`${lines.join("\n")}\n`, { level: 9 }));
  }).pipe(Effect.scoped) as any,
);
