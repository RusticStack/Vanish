// Records what the TypeScript server answers for a generated set of transcripts.
// Run from the repository root:
//   cp rust/crates/vanish-usage/tests/fixtures/generate.ts apps/server/zz-usage-fixtures.ts
//   node apps/server/zz-usage-fixtures.ts
//   rm apps/server/zz-usage-fixtures.ts
import * as NodeCrypto_ from "node:crypto";
import * as NodeFSP from "node:fs/promises";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeSqlite from "node:sqlite";
import * as NodeZlib from "node:zlib";

import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import * as HostProcess from "@t3tools/shared/HostProcess";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";
import * as SqlClient from "effect/sql/SqlClient";
import { HttpClient, HttpClientResponse } from "effect/http";

import {
  applyUsageLimitsUpdate,
  resolveUsageLimitsAfterProbe,
} from "@t3tools/provider-core/server/usageLimits";

import * as BackgroundPolicy from "./src/background/BackgroundPolicy.ts";
import {
  claudeRateLimitEventToUpdate,
  claudeUsageResponseToLimits,
} from "./src/provider/claudeUsageLimits.ts";
import * as HostPowerMonitor from "./src/background/HostPowerMonitor.ts";
import * as ServerSecretStore from "./src/auth/ServerSecretStore.ts";
import * as ServerConfig from "./src/config.ts";
import * as Sqlite from "./src/persistence/Sqlite.ts";
import * as AntigravityUsage from "./src/provider/Drivers/AntigravityUsage.ts";
import * as ProviderHostLive from "./src/provider/ProviderHostLive.ts";
import * as ServerSettings from "./src/serverSettings.ts";
import * as CodexUsageHistory from "./src/usage/CodexUsageHistory.ts";
import * as UsageService from "./src/usage/UsageService.ts";

const OUT = NodePath.resolve("rust/crates/vanish-usage/tests/fixtures");
const json = (value: unknown) => JSON.stringify(value);
const lines = (...values: unknown[]) =>
  values.map((v) => (typeof v === "string" ? v : json(v)) + "\n").join("");

// ---------------------------------------------------------------------------- Claude

const claude = (
  id: string | null,
  model: string,
  usage: Record<string, unknown>,
  extra: Record<string, unknown> = {},
  at = "2026-08-01T10:00:00Z",
) => ({
  type: "assistant",
  timestamp: at,
  ...(id === null ? {} : { requestId: "req_" + id }),
  sessionId: "claude-session-" + model,
  message: { ...(id === null ? {} : { id: "msg_" + id }), model, usage },
  ...extra,
});

const basic =
  lines(
    claude("1", "claude-fable-5", { input_tokens: 2, cache_read_input_tokens: 67934, cache_creation_input_tokens: 1097, output_tokens: 3 }),
    claude("1", "claude-fable-5", { input_tokens: 2, cache_read_input_tokens: 67934, cache_creation_input_tokens: 1097, output_tokens: 264, output_tokens_details: { thinking_tokens: 120 } }),
    claude("adv", "claude-opus-5-5", {
      input_tokens: 4, cache_read_input_tokens: 118320, cache_creation_input_tokens: 2676, output_tokens: 4506,
      output_tokens_details: { thinking_tokens: 1700 }, speed: "standard",
      iterations: [
        { type: "message", input_tokens: 2, output_tokens: 141 },
        { type: "advisor_message", model: "claude-fable-5-1", input_tokens: 54204, cache_read_input_tokens: 0, cache_creation_input_tokens: 500,
          cache_creation: { ephemeral_5m_input_tokens: 200, ephemeral_1h_input_tokens: 300 }, output_tokens: 4229, output_tokens_details: { thinking_tokens: 5000 } },
      ],
    }),
    claude("fast", "claude-fable-5", { input_tokens: 100, output_tokens: 50, speed: "fast" }),
    claude("ttl", "claude-opus-4-5-20251101", { input_tokens: 0, cache_creation_input_tokens: 1000000, cache_creation: { ephemeral_5m_input_tokens: 400000, ephemeral_1h_input_tokens: 600000 }, output_tokens: 0 }),
    claude("cost", "claude-unknown-model", { input_tokens: 7, output_tokens: 9 }, { costUSD: 0.125 }),
    claude("synth", "<synthetic>", { input_tokens: 5, output_tokens: 5 }),
    claude(null, "claude-fable-5", { input_tokens: 11, output_tokens: 13 }),
    claude(null, "claude-fable-5", { input_tokens: 11, output_tokens: 13 }),
    claude("late", "claude-fable-5", { input_tokens: 1, output_tokens: 2 }, {}, "2026-08-02T03:30:00.250+02:00"),
    claude("outside", "claude-fable-5", { input_tokens: 999, output_tokens: 999 }, {}, "2026-05-01T00:00:00Z"),
    claude("bad", "claude-fable-5", { input_tokens: "x", output_tokens: 1 }),
    claude("negative", "claude-fable-5", { input_tokens: -4, output_tokens: 3.5 }),
    claude("nomodel", "", { input_tokens: 4, output_tokens: 3 }),
    '{"type":"assistant","usage": broken',
    { type: "user", timestamp: "2026-08-01T10:00:00Z", message: { content: "no tokens here" } },
  ) + json(claude("tail", "claude-fable-5", { input_tokens: 10, output_tokens: 20 }));

const archived = lines(
  claude("1", "claude-fable-5", { input_tokens: 2, cache_read_input_tokens: 67934, cache_creation_input_tokens: 1097, output_tokens: 264 }),
  claude("z", "claude-sonnet-5", { input_tokens: 300, output_tokens: 400 }),
);

// ---------------------------------------------------------------------------- Codex

const at = (s: string) => "2026-08-01T05:" + s + "Z";
const meta = (id: string, time = at("00:00.000"), extra: Record<string, unknown> = {}) => ({
  type: "session_meta", timestamp: time, payload: { type: "session_meta", id, ...extra },
});
const context = (model: string, turn_id?: string, time = at("00:01.000")) => ({
  type: "turn_context", timestamp: time, payload: { type: "turn_context", model, ...(turn_id ? { turn_id } : {}) },
});
const counters = (input: number, output: number, cached = 0, write = 0, reasoning = 0) => ({
  input_tokens: input, cached_input_tokens: cached, cache_write_input_tokens: write,
  output_tokens: output, reasoning_output_tokens: reasoning, total_tokens: input + output,
});
const counted = (last: unknown, total?: unknown, time = at("00:02.000")) => ({
  type: "event_msg", timestamp: time,
  payload: { type: "token_count", info: { last_token_usage: last, total_token_usage: total } },
});
const request = (response_id: string | undefined, usage: unknown, time = at("00:03.000")) => ({
  type: "token_usage_record", timestamp: time, payload: { response_id, usage },
});
const tier = (service_tier: string | null, time = at("00:01.500")) => ({
  type: "event_msg", timestamp: time, payload: { type: "thread_settings_applied", thread_settings: { service_tier } },
});

const rolloutA = lines(
  meta("session"),
  context("gpt-6-astra", "turn-a"),
  counted(counters(19239, 299, 11008, 0, 116), counters(19239, 299, 11008, 0, 116), at("00:02.000")),
  counted(counters(19239, 299, 11008, 0, 116), counters(19239, 299, 11008, 0, 116), at("00:02.500")),
  counted(counters(300000, 1000, 100000, 50), counters(319239, 1299, 111008, 50, 116), at("00:04.000")),
);

const rolloutLedger = lines(
  meta("session-ledger", at("00:00.000"), { model_provider: "openai" }),
  context("gpt-6-sol", "turn-1"),
  request(undefined, counters(100, 20), at("00:05.000")),
  counted(counters(100, 20), counters(100, 20), at("00:06.000")),
  request(undefined, counters(150, 10), at("00:07.000")),
  request(undefined, counters(50, 5), at("00:08.000")),
  tier("priority"),
  context("gpt-6-astra", "turn-2"),
  request(undefined, counters(50, 5), at("00:09.000")),
  tier("ultrafast"),
  request(undefined, counters(30, 5), at("00:10.000")),
  tier("default"),
  context("gpt-6-sol", "turn-3"),
  request(undefined, counters(200, 30), at("00:11.000")),
  counted(counters(200, 30), counters(580, 75), at("00:12.000")),
);

const rolloutResume = lines(
  meta("session-resume"),
  context("gpt-resume"),
  counted(counters(100, 20), counters(1000, 200)),
  request("response-1", counters(80, 10)),
  counted(counters(80, 10), counters(580, 110)),
  counted(counters(80, 10), counters(580, 110)),
  request("compaction", counters(90, 15)),
  context("gpt-resume"),
  counted({ ...counters(0, 0), total_tokens: 40 }, counters(580, 110)),
  request("response-2", counters(30, 5)),
  counted(counters(30, 5), counters(610, 115)),
  context("gpt-resume"),
  counted(counters(20, 2), counters(630, 117)),
  request("interrupted", counters(40, 4)),
  context("gpt-resume"),
  counted(counters(10, 1), counters(680, 122)),
  request("", counters(15, 3)),
  context("gpt-resume"),
  request("upgraded", counters(25, 5)),
  counted(counters(25, 5), counters(720, 130)),
  request("", counters(10, 1)),
  counted(counters(10, 1), counters(730, 131)),
  counted(counters(10, 1), counters(730, 131)),
);

const fork = at("00:00.000");
const rolloutFork = lines(
  meta("child", fork, { forked_from_id: "parent" }),
  meta("parent", fork),
  context("gpt-fork", undefined, fork),
  counted(counters(100, 10), counters(100, 10), at("00:00.001")),
  counted(counters(200, 20), counters(300, 30), at("00:00.002")),
  counted(counters(200, 20), counters(500, 50), at("00:06.000")),
  counted(counters(400, 40), counters(900, 90), at("00:06.100")),
);
const rolloutSpawn = lines(
  meta("spawned", fork, { source: { subagent: { thread_spawn: { parent_thread_id: "parent" } } } }),
  context("gpt-spawn", undefined, fork),
  counted(counters(100, 10), undefined, at("00:00.001")),
);
const rolloutRestart = lines(
  meta("restart"),
  context("gpt-restart"),
  counted(counters(100, 20), counters(100, 20)),
  counted(counters(30, 5), counters(30, 5)),
  counted(counters(10, 2), counters(40, 7)),
  counted({ input_tokens: 5 }, counters(1, 1), at("00:09.000")),
  counted({ input_tokens: "many", output_tokens: 1 }, undefined, at("00:10.000")),
  request("impossible", counters(1, 1, 5), at("00:11.000")),
  counted(counters(12, 3), counters(52, 10), at("00:12.000")),
);
const rolloutOther = lines(meta("other-account"), context("gpt-6-sol"), counted(counters(500, 70, 100)));

// ---------------------------------------------------------------------------- Antigravity

function protoNumber(field: number, value: number): number[] {
  const varint = (number: number) => {
    const bytes: number[] = [];
    do {
      const byte = number % 128;
      number = Math.floor(number / 128);
      bytes.push(byte + (number > 0 ? 128 : 0));
    } while (number > 0);
    return bytes;
  };
  return [...varint(field * 8), ...varint(value)];
}
function protoBytes(field: number, bytes: readonly number[]): number[] {
  const encoded = protoNumber(field, bytes.length);
  encoded[0] = encoded[0]! + 2;
  return [...encoded, ...bytes];
}
const protoText = (field: number, value: string) => protoBytes(field, [...Buffer.from(value)]);
const hex = (bytes: number[]) => Buffer.from(bytes).toString("hex");
const stamp = protoNumber(1, Date.parse("2026-08-01T12:00:00Z") / 1000);
const agUsage = [...protoNumber(2, 100), ...protoNumber(3, 40), ...protoNumber(4, 5), ...protoNumber(5, 20), ...protoNumber(9, 10), ...protoText(11, "response-1")];
const retry = [...protoNumber(1, 1026), ...protoNumber(2, 12), ...protoNumber(3, 3), ...protoText(11, "retry-1")];
const agGeneration = protoBytes(1, [...protoBytes(4, agUsage), ...protoText(19, "Gemini 3 Pro"), ...protoBytes(9, protoBytes(4, stamp))]);
const agStep = [...protoBytes(9, agUsage), ...protoBytes(8, stamp), ...protoBytes(28, protoBytes(2, retry))];
const agKnown = [...protoBytes(9, [...protoNumber(1, 1187), ...protoNumber(2, 1000), ...protoNumber(3, 30), ...protoText(11, "response-2")]), ...protoBytes(8, stamp)];
const database = { sqlite: [["gen_metadata", 0, hex(agGeneration)], ["steps", 0, hex(agStep)], ["steps", 1, hex(agKnown)]] };

// ---------------------------------------------------------------------------- Limits

const t = (second: number) => "2026-09-03T12:00:" + String(second).padStart(2, "0") + ".000Z";
const money = (amount_minor: number, currency = "USD") => ({ amount_minor, currency, exponent: 2 });
const responses = [
  { rate_limits_available: false, rate_limits: null },
  { rate_limits_available: true, rate_limits: null },
  { rate_limits_available: true, rate_limits: {
    five_hour: { utilization: 54, resets_at: "2026-07-18T14:39:00Z" },
    seven_day: { utilization: 118.4, resets_at: "2026-07-24T08:59:00+02:00" },
    seven_day_opus: { utilization: 3, resets_at: null },
    model_scoped: [
      { display_name: "Fable 5.2 (preview)", utilization: 73, resets_at: "not a date" },
      { display_name: "Ghost", utilization: null, resets_at: null },
      { display_name: "Opus", utilization: 1, resets_at: null },
    ],
    extra_usage: { is_enabled: false, monthly_limit: null, used_credits: null, utilization: null },
  } },
  { rate_limits_available: true, rate_limits: { five_hour: null, seven_day: null,
    spend: { enabled: true, used: money(4631), limit: money(50000), percent: 9 },
    extra_usage: { is_enabled: true, used_credits: 30000, monthly_limit: 50000, utilization: 60 } } },
  { rate_limits_available: true, rate_limits: { five_hour: { utilization: 12, resets_at: null },
    spend: { enabled: true, used: money(4631, "EUR"), limit: money(50000), percent: 9 },
    extra_usage: { is_enabled: true, used_credits: 30000, monthly_limit: 50000, utilization: 60 } } },
  { rate_limits_available: true, rate_limits: { extra_usage: { is_enabled: true, used_credits: 0, monthly_limit: 0, utilization: 33 } } },
];
const events = [
  { rateLimitType: "seven_day", utilization: 0.85, resetsAt: 1784000000 },
  { rateLimitType: "five_hour", utilization: 1.5 },
  { rateLimitType: "seven_day_overage_included", utilization: 0.5 },
  { rateLimitType: "seven_day_overage_included", utilization: 0.5, overage: "Fable 5.2" },
  { rateLimitType: "seven_day_opus", utilization: 0.5 },
  { rateLimitType: "five_hour" },
];
const bar = (id: string, usedPercent: number, extra: object = {}) =>
  ({ id, kind: id === "five_hour" ? "session" : "weekly", label: id, usedPercent, ...extra });
const full = (at: number, ...windows: object[]) => ({ checkedAt: t(at), windows });
const failed = (at: number) => ({ checkedAt: t(at), windows: [], unavailable: { reason: "probeFailed" } });
const good = full(0, bar("five_hour", 40, { windowDurationMins: 300, resetsAt: t(50) }), bar("seven_day", 20));
type Op = { probe: object | null } | { update: object[]; at: string };
const tick = (at: number, ...update: object[]): Op => ({ update, at: t(at) });
const probe = (value: object | null): Op => ({ probe: value });
const sequences: Op[][] = [
  [tick(1, bar("five_hour", 10)), probe(failed(2)), probe(full(3, bar("seven_day", 5))), probe(null), tick(4)],
  [probe(good), tick(5, bar("five_hour", 40), bar("seven_day", 20)), tick(6, bar("five_hour", 55)),
    tick(7, bar("monthly", 100)), probe(full(3, bar("five_hour", 1))), probe(full(9, bar("five_hour", 2)))],
  [probe(good), tick(5, bar("seven_day", 30)), tick(12, bar("five_hour", 60)), probe(full(8, bar("five_hour", 3))),
    tick(13, bar("five_hour", 61)), probe(full(10, bar("seven_day", 4))), probe(failed(20))],
  [probe({ checkedAt: t(0), windows: [], unavailable: { reason: "unsupported" } }), tick(1, bar("five_hour", 9)), probe(good)],
  [probe(good), probe(failed(1)), probe(null), probe(failed(2)), tick(3, bar("five_hour", 9)), probe(failed(4))],
  [probe({ ...good, checkedAt: t(30), resetCredits: { availableCount: 2 }, zeroSpendCap: true }),
    probe({ ...good, checkedAt: t(10), resetCredits: { availableCount: 1 } }), tick(31, bar("seven_day", 99)),
    probe({ checkedAt: t(5), windows: [], needsUsageAccess: true })],
  [tick(1, bar("five_hour", 9)), probe(full(0, bar("seven_day", 1))), tick(2, bar("five_hour", 8)), probe(full(1, bar("seven_day", 2)))],
];

function recordLimits() {
  return {
    responses: responses.map((response) => ({ response, expected: claudeUsageResponseToLimits({ response: response as never, checkedAt: t(0) }) })),
    events: events.map((event) => ({ event, expected: claudeRateLimitEventToUpdate(event as never, { overageIncluded: (event as { overage?: string }).overage }) ?? null })),
    sequences: sequences.map((ops) => {
      let published: never | undefined;
      return ops.map((op) => {
        published = ("probe" in op
          ? resolveUsageLimitsAfterProbe({ published, probed: (op.probe ?? undefined) as never })
          : applyUsageLimitsUpdate({ previous: published, update: { windows: op.update as never }, checkedAt: op.at })) as never;
        return { ...op, expected: published ?? null };
      });
    }),
  };
}

// ---------------------------------------------------------------------------- Scenario

type Content = string | { zstd: string } | { sqlite: (string | number)[][] };
const rates = {
  "claude-fable-5": { litellm_provider: "anthropic", input_cost_per_token: 1e-5, output_cost_per_token: 5e-5, cache_read_input_token_cost: 1e-6, cache_creation_input_token_cost: 1.25e-5, provider_specific_entry: { fast: 6 } },
  "claude-fable-5-1": { input_cost_per_token: 1e-5, output_cost_per_token: 5e-5 },
  "anthropic/claude-opus-5-5": { input_cost_per_token: 5e-6, output_cost_per_token: 25e-6, cache_read_input_token_cost: 5e-7 },
  "bedrock/claude-opus-5-5": { input_cost_per_token: 9e-6, output_cost_per_token: 9e-5 },
  "claude-opus-4-5-20251101": { input_cost_per_token: 5e-6, output_cost_per_token: 25e-6, cache_read_input_token_cost: 5e-7, cache_creation_input_token_cost: 6.25e-6, cache_creation_input_token_cost_above_1hr: 1e-5 },
  "claude-sonnet-5": { alias_of: "claude-fable-5-1" },
  "gpt-6-astra": { input_cost_per_token: 2e-6, output_cost_per_token: 1e-5, cache_read_input_token_cost: 2e-7, input_cost_per_token_priority: 4e-6, output_cost_per_token_priority: 2e-5,
    input_cost_per_token_ultrafast: 8e-6, output_cost_per_token_ultrafast: 4e-5, input_cost_per_token_above_272k_tokens: 4e-6, output_cost_per_token_above_272k_tokens: 1.5e-5 },
  "gpt-6-sol": { input_cost_per_token: 1e-6, output_cost_per_token: 4e-6 },
  "gemini-3-pro": { input_cost_per_token: 2e-6, output_cost_per_token: 12e-6, cache_read_input_token_cost: 2e-7 },
  "claude-opus-4-6": { input_cost_per_token: 5e-6, output_cost_per_token: 25e-6 },
  "gemini-3.5-flash": { input_cost_per_token: 3e-7, output_cost_per_token: 2.5e-6 },
};

const instance = (driver: string, config: object, extra: object = {}) => ({ driver, enabled: true, usageAccess: "allowed", config, ...extra });
const settings = {
  usageHistoryRetentionDays: "unlimited",
  usagePriceOverrides: { "my-local-model": { inputCostPerMillionTokens: 2, outputCostPerMillionTokens: 8, cacheReadCostPerMillionTokens: 0.5 } },
  usageModelAliases: { "claude-alias-x": "claude-fable-5" },
  providerInstances: {
    claudeAgent: instance("claudeAgent", { homePath: "$HOME/claude" }),
    claude_work: instance("claudeAgent", { homePath: "$HOME/claude-work" }),
    claude_same: instance("claudeAgent", { homePath: "$HOME/claude" }),
    claude_env: instance("claudeAgent", {}, { environment: [{ name: "CLAUDE_CONFIG_DIR", value: "$HOME/claude-env", sensitive: false }] }),
    claude_denied: instance("claudeAgent", { homePath: "$HOME/claude-denied" }, { usageAccess: "denied" }),
    claude_unasked: { driver: "claudeAgent", enabled: true, config: { homePath: "$HOME/claude-unasked" } },
    claude_gone: instance("claudeAgent", { homePath: "$HOME/claude-gone" }),
    codex: instance("codex", { homePath: "$HOME/codex" }),
    codex_other: instance("codex", { homePath: "$HOME/codex-other" }),
    antigravity: instance("antigravity", {}),
  },
};

const day = { timeZone: "UTC", sinceDay: "2026-07-31", untilDay: "2026-08-02" };
const reads = [
  day,
  { ...day, timeZone: "America/Los_Angeles" },
  { ...day, resolution: "hour", sinceTime: "2026-08-01T04:00:00Z", untilTime: "2026-08-01T11:00:00Z" },
  { ...day, modelFilter: { include: [{ provider: "codex", model: "gpt-6-astra" }, { provider: "claude", model: "claude-fable-5" }] } },
  { ...day, modelFilter: { exclude: [{ provider: "claude", model: "claude-fable-5" }] } },
  { ...day, sinceDay: "2026-06-01", untilDay: "2026-06-02" },
];

const steps: { write: Record<string, Content>; remove?: string[]; reads: unknown[] }[] = [
  {
    write: {
      "claude/projects/p/basic.jsonl": basic,
      "claude/projects/p/nested/old.jsonl.zst": { zstd: archived },
      "claude/projects/p/ignored.txt": "usage",
      "claude-work/projects/q/w.jsonl": lines(claude("w", "claude-alias-x", { input_tokens: 40, output_tokens: 2 })),
      "claude-env/projects/r/e.jsonl": lines(claude("e", "my-local-model", { input_tokens: 1000, cache_read_input_tokens: 200, output_tokens: 300 })),
      "claude-denied/projects/r/d.jsonl": lines(claude("d", "claude-fable-5", { input_tokens: 77, output_tokens: 77 })),
      "claude-unasked/projects/r/u.jsonl": lines(claude("u", "claude-fable-5", { input_tokens: 88, output_tokens: 88 })),
      "codex/sessions/2026/08/01/rollout-a.jsonl": rolloutA,
      "codex/sessions/2026/08/01/rollout-ledger.jsonl": rolloutLedger,
      "codex/sessions/2026/08/01/rollout-resume.jsonl": rolloutResume,
      "codex/sessions/2026/08/01/rollout-fork.jsonl": rolloutFork,
      "codex/sessions/2026/08/01/rollout-spawn.jsonl": rolloutSpawn,
      "codex/sessions/2026/08/01/rollout-restart.jsonl": rolloutRestart,
      "codex/archived_sessions/rollout-a.jsonl": rolloutA,
      "codex-other/sessions/other.jsonl.zst": { zstd: rolloutOther },
      "antigravity/conversations/session-1.db": database,
    },
    reads,
  },
  {
    write: {
      "claude/projects/p/basic.jsonl":
        basic + "\n" + lines(claude("new", "claude-fable-5", { input_tokens: 123, output_tokens: 45 })),
      "codex/sessions/2026/08/01/rollout-a.jsonl":
        rolloutA + lines(counted(counters(1000, 100), counters(320239, 1399, 111008, 50, 116), at("00:20.000"))),
      "codex/sessions/2026/08/01/rollout-ledger.jsonl": lines(meta("session-ledger"), context("gpt-6-sol"), request("r", counters(1, 1))),
      "codex/sessions/2026/08/01/rollout-restart.jsonl": rolloutRestart + lines(counted(counters(9, 9), counters(61, 19), at("00:13.000"))),
    },
    remove: ["claude-work/projects/q/w.jsonl"],
    reads: [day],
  },
];

// What the server's database holds for the turn whose rollout names no service tier.
const turns = [
  { nativeTurnId: "turn-a", nativeThreadId: "session", selection: { instanceId: "codex", model: "gpt-6-astra", options: [{ id: "serviceTier", value: "priority" }] } },
];

const seedHistory = Effect.gen(function* () {
  const sql = yield* SqlClient.SqlClient;
  const encode = (value: unknown) => json(value);
  for (const turn of turns) {
    const id = turn.nativeTurnId;
    const run = { id: "run-" + id, activeAttemptId: "attempt-" + id, status: "running", modelSelection: turn.selection };
    yield* sql`INSERT INTO orchestration_v2_projection_run_attempts ${sql.insert({
      attempt_id: run.activeAttemptId, thread_id: "thread-" + id, run_id: run.id, attempt_ordinal: 1, root_node_id: "node-" + id,
      provider: "codex", provider_thread_id: "provider-thread-" + id, provider_turn_id: "turn-" + id, status: "completed",
      payload_json: encode({ nativeThreadId: turn.nativeThreadId }),
    })}`;
    yield* sql`INSERT INTO orchestration_v2_projection_provider_turns ${sql.insert({
      provider_turn_id: "turn-" + id, thread_id: "thread-" + id, provider_thread_id: "provider-thread-" + id, node_id: "node-" + id,
      run_attempt_id: run.activeAttemptId, ordinal: 1, status: "completed",
      payload_json: encode({ nativeTurnRef: { driver: "codex", nativeId: id, strength: "strong" } }),
    })}`;
    yield* sql`INSERT INTO orchestration_events ${sql.insert({
      event_id: "event-" + id, aggregate_kind: "thread", stream_id: "thread-" + id, stream_version: 1, event_type: "run.updated",
      occurred_at: "2026-08-01T10:00:00Z", actor_kind: "system", metadata_json: "{}", application_event_version: 2, payload_json: encode(run),
    })}`;
  }
});

async function apply(home: string, step: (typeof steps)[number]) {
  for (const [relative, content] of Object.entries(step.write)) {
    const path = NodePath.join(home, relative);
    await NodeFSP.mkdir(NodePath.dirname(path), { recursive: true });
    if (typeof content === "string") await NodeFSP.writeFile(path, content);
    else if ("zstd" in content) await NodeFSP.writeFile(path, NodeZlib.zstdCompressSync(content.zstd));
    else {
      const db = new NodeSqlite.DatabaseSync(path);
      db.exec("CREATE TABLE gen_metadata (idx INTEGER, data BLOB); CREATE TABLE steps (idx INTEGER, metadata BLOB)");
      for (const [table, idx, blob] of content.sqlite) {
        db.prepare("INSERT INTO " + table + " VALUES (?, ?)").run(idx as number, Buffer.from(blob as string, "hex"));
      }
      db.close();
    }
  }
  for (const relative of step.remove ?? []) await NodeFSP.rm(NodePath.join(home, relative));
}

const home = await NodeFSP.realpath(await NodeFSP.mkdtemp(NodePath.join(NodeOS.tmpdir(), "vanish-usage-fixtures-")));
const replaced = (text: string) => text.replaceAll("$HOME", home.replaceAll("\\", "/"));
// The old server named account folders by a hash of the id.
const profile = NodeCrypto_.createHash("sha256").update("antigravity").digest("hex");
const portable = (value: unknown): unknown => {
  if (typeof value === "string") {
    if (!value.includes(home)) return value;
    return value.replaceAll(home, "$HOME").replaceAll("\\", "/").replace(profile, "<antigravity>");
  }
  if (Array.isArray(value)) return value.map(portable);
  if (value !== null && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, portable(v)]));
  }
  return value;
};

const layer = AntigravityUsage.layer.pipe(
  Layer.provideMerge(ProviderHostLive.layer),
  Layer.provideMerge(CodexUsageHistory.layer.pipe(Layer.provideMerge(Sqlite.layerMemory))),
  Layer.provideMerge(BackgroundPolicy.layer.pipe(Layer.provide(Layer.effect(HostPowerMonitor.HostPowerMonitor, HostPowerMonitor.make())))),
  Layer.provideMerge(ServerSecretStore.layer),
  Layer.provideMerge(ServerConfig.layerTest(process.cwd(), NodePath.join(home, "state"))),
  Layer.provideMerge(Layer.mergeAll(NodeServices.layer, NodeCrypto.layer)),
  Layer.provideMerge(Layer.succeed(HostProcess.Platform, process.platform)),
  Layer.provideMerge(Layer.succeed(HostProcess.Hostname, "usage-test-host")),
  Layer.provideMerge(Layer.succeed(HostProcess.HomeDirectory, home)),
  Layer.provideMerge(ServerSettings.layerTest(JSON.parse(replaced(json(settings))))),
  Layer.provideMerge(
    Layer.succeed(HttpClient.HttpClient, HttpClient.make((request) =>
      Effect.succeed(HttpClientResponse.fromWeb(request, Response.json(rates))))),
  ),
  Layer.provideMerge(Layer.succeed(HostProcess.Environment, { HOME: home, ANTIGRAVITY_DATA_DIR: NodePath.join(home, "antigravity") })),
);

const program = Effect.gen(function* () {
  yield* seedHistory;
  const usage = yield* UsageService.make;
  const expected: unknown[] = [];
  for (const step of steps) {
    yield* Effect.promise(() => apply(home, step));
    for (const input of step.reads) {
      const summary = yield* usage.readSummary(input as never);
      expected.push(portable({
        buckets: summary.buckets,
        sources: summary.sources.map((source) => ({ ...source, fingerprint: { provider: source.fingerprint.provider, resolvedHomePath: source.fingerprint.resolvedHomePath } })),
        accessRequests: summary.accessRequests ?? [],
        modelFilter: summary.modelFilter,
      }));
    }
  }
  return expected;
});

const expected = await Effect.runPromise(Effect.scoped(program.pipe(Effect.provide(layer))) as Effect.Effect<unknown[]>);
await NodeFSP.writeFile(NodePath.join(OUT, "cases.json"), JSON.stringify({ settings, rates, turns, steps }, null, 1) + "\n");
await NodeFSP.writeFile(NodePath.join(OUT, "expected.json"), JSON.stringify(expected, null, 1) + "\n");
await NodeFSP.writeFile(NodePath.join(OUT, "limits.json"), JSON.stringify(recordLimits(), null, 1) + "\n");
await NodeFSP.rm(home, { recursive: true, force: true });
console.log("recorded", expected.length, "summaries");
process.exit(0);
