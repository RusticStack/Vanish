// Writes what the TypeScript functions this crate ports return for a set of inputs.
// Not part of the Rust build. To regenerate, copy this file to
// apps/server/replays/zz_vanish_functions.test.ts, run from the repository root
//   VANISH_DUMP_DIR=<crate>/tests/fixtures/functions vp test run apps/server/replays/zz_vanish_functions.test.ts
// with HOME/USERPROFILE/CODEX_HOME pointing at an empty directory, and delete the copy.
import * as NodeFS from "node:fs";
import * as DateTime from "effect/DateTime";
import * as Option from "effect/Option";
import { SKILL_MENTION_PATTERN } from "@t3tools/shared/composerInlineTokens";
import { it } from "vite-plus/test";

import {
  describeMcpElicitation,
  persistableCodexMcpTool,
  toMcpElicitationResponse,
} from "../src/provider/CodexMcpElicitation.ts";
import {
  applyPreferredCodexDefaultModel,
  mapCodexModelCapabilities,
} from "../src/provider/CodexProvider.ts";
import {
  codexMessageResetAt,
  codexRateLimitsToLimits,
  codexRateLimitsToUpdate,
  codexUsageLimitResetAt,
  mergeCodexRateLimits,
} from "../src/provider/codexUsageLimits.ts";

const OUT = process.env.VANISH_DUMP_DIR!;
const write = (name: string, cases: unknown) =>
  NodeFS.writeFileSync(`${OUT}/${name}.json`, `${JSON.stringify(cases, null, 1)}\n`);

function elicitations() {
  const form = (properties: object, required: string[] = []) => ({
    mode: "form",
    requestedSchema: { type: "object", properties, required },
  });
  const choices = [
    { const: "once", title: "Allow once" },
    { const: "session", title: "Allow for this session" },
    { const: "always", title: "Always allow Safari" },
  ];
  const approval = form({ approval: { type: "string", oneOf: choices } }, ["approval"]);
  const inputs: Array<Record<string, unknown>> = [
    { ...approval, message: "Allow ChatGPT to use Safari?", _meta: { app_name: "Safari", persist: ["session", "always"] } },
    { ...approval, message: "Allow ChatGPT to use Safari?" },
    { ...form({ email: { type: "string", format: "email" } }, ["email"]), message: "Email?" },
    { ...form({}), message: "Run tool?", _meta: { codex_approval_kind: "mcp_tool_call", tool_name: "read_thing", persist: ["session", "always"] } },
    { ...form({}), message: "Run tool?", _meta: { codex_approval_kind: "mcp_tool_call", tool_name: "read thing", persist: "always" } },
    { ...form({}), message: "Open?", _meta: { allowPersistentApproval: true, target: { name: "Notes" } } },
    { ...form({ persist: { type: "boolean", title: "Don't ask again" } }), message: "Ok?", _meta: { connector_name: "Mail" } },
    { ...form({ remember: { type: "boolean", title: "Remember always", default: false } }), message: "Ok?" },
    { ...form({ approval: { type: "string", enum: ["approve", "approve_for_session"], enumNames: ["Yes", "Yes, this session"] } }, ["approval"]), message: "Ok?" },
    { ...form({ approval: { type: "string", enum: ["Allow once only", "Allow this time"] }, note: { type: "string", default: "n" } }, ["approval"]), message: "Ok?" },
    { mode: "url", url: "https://example.com", elicitationId: "e1", message: "Sign in" },
    { mode: "openai/form", requestedSchema: null, message: "Plain" },
  ];
  return inputs.map((extra) => {
    const params = { serverName: "computer-use", threadId: "t", turnId: "u", ...extra } as never;
    return {
      params,
      described: describeMcpElicitation(params),
      tool: persistableCodexMcpTool(params) ?? null,
      responses: Object.fromEntries(
        (["accept", "acceptForSession", "acceptAlways", "decline", "cancel"] as const).map(
          (decision) => [decision, toMcpElicitationResponse(params, decision)],
        ),
      ),
    };
  });
}

function usage() {
  const window = (usedPercent: number, extra: object = {}) => ({ usedPercent, ...extra });
  const snapshots = [
    { limitId: "codex", planType: "team", primary: window(0, { resetsAt: 1_784_000_000, windowDurationMins: 300 }), secondary: window(14, { resetsAt: 1_784_500_000, windowDurationMins: 10080 }), individualLimit: { remainingPercent: 0, resetsAt: 1_796_083_200 } },
    { planType: "plus", primary: window(12, { resetsAt: 1_784_000_000 }), secondary: window(147) },
    { planType: "free", primary: window(-3), secondary: null },
    { planType: "go", primary: window(100, { resetsAt: 1_796_000_000 }) },
    { limitId: "codex_bengalfox", primary: window(90) },
    { primary: window(100, { resetsAt: 1_796_000_000 }), secondary: window(100, { resetsAt: 1_796_500_000 }) },
    { primary: window(100), secondary: window(100, { resetsAt: 1_796_500_000 }) },
    { individualLimit: { remainingPercent: 0, resetsAt: 1_796_083_200 } },
    { secondary: window(51, { windowDurationMins: 10080 }) },
    { planType: "plus" },
  ];
  const checkedAt = "2026-07-18T10:00:00.000Z";
  return {
    snapshots: snapshots.map((snapshot) => ({
      snapshot,
      limits: codexRateLimitsToLimits({ snapshot, checkedAt }),
      exhaustedUntil: codexUsageLimitResetAt(snapshot),
    })),
    responses: [
      {
        rateLimits: { limitId: "codex_bengalfox", primary: window(1) },
        rateLimitsByLimitId: { codex: { secondary: window(42, { windowDurationMins: 10080 }) } },
        rateLimitResetCredits: { availableCount: 2, credits: [{ status: "available", expiresAt: 1_790_000_000 }, { status: "redeemed", expiresAt: 1_780_000_000 }, { status: "available", expiresAt: 1_785_000_000 }] },
      },
      { rateLimits: snapshots[0], rateLimitResetCredits: { availableCount: -1 } },
    ].map((response) => ({
      response,
      limits: codexRateLimitsToLimits({
        snapshot: response.rateLimits as never,
        rateLimitsByLimitId: (response as never as { rateLimitsByLimitId?: never }).rateLimitsByLimitId,
        resetCredits: response.rateLimitResetCredits as never,
        checkedAt,
      }),
    })),
    updates: snapshots.flatMap((update, index) => {
      const previous = snapshots[(index + snapshots.length - 1) % snapshots.length]!;
      return [previous, snapshots[0]!].map((before) => ({
        previous: before,
        update,
        changed: codexRateLimitsToUpdate(update, before)?.windows ?? [],
        merged: mergeCodexRateLimits(before, update) ?? null,
      }));
    }),
  };
}

function resetTexts() {
  const cases: Array<[string, string, string]> = [
    ["You've hit your usage limit. Try again at 3:37 PM.", "2026-07-18T10:00:00.000Z", "Europe/Berlin"],
    ["try again at 3:37 AM.", "2026-07-18T10:00:00.000Z", "Europe/Berlin"],
    ["try again at Nov 11th, 2026 12:05 AM.", "2026-07-18T10:00:00.000Z", "America/New_York"],
    ["try again at Nov 1st, 2026 1:30 AM.", "2026-07-18T10:00:00.000Z", "America/New_York"],
    ["try again at Mar 8th, 2026 2:30 AM.", "2026-01-18T10:00:00.000Z", "America/New_York"],
    ["try again at Jan 2nd, 2020 3:00 PM.", "2026-07-18T10:00:00.000Z", "UTC"],
    ["try again at 12:00 PM.", "2026-07-18T11:59:59.000Z", "UTC"],
    ["try again later", "2026-07-18T10:00:00.000Z", "UTC"],
  ];
  return cases.map(([message, failedAt, zone]) => ({
    message,
    failedAt,
    zone,
    resetAt: codexMessageResetAt(
      message,
      DateTime.makeUnsafe(failedAt),
      Option.getOrThrow(DateTime.zoneMakeNamed(zone)),
    ),
  }));
}

function models() {
  const model = (name: string, extra: object = {}) => ({
    id: name,
    model: name,
    displayName: name.toUpperCase(),
    description: "",
    hidden: false,
    isDefault: false,
    defaultReasoningEffort: "low",
    supportedReasoningEfforts: ["minimal", "low", "medium", "xhigh", "odd"].map((reasoningEffort) => ({ reasoningEffort, description: "" })),
    ...extra,
  });
  const lists = [
    [
      model("gpt-5.6-terra", { isDefault: true, inputModalities: ["text", "audio"] }),
      model("openai.gpt-6-astra", { serviceTiers: [{ id: "priority", name: "Fast", description: "1.5x" }, { id: "ultrafast", name: "Ultrafast", description: "x" }], defaultServiceTier: "priority" }),
      model("other", { additionalSpeedTiers: ["fast", "flex"], defaultServiceTier: "gone", availableAccessPrograms: { cyber: ["daybreakBlue"] } }),
    ],
    [model("x", { isDefault: true, supportedReasoningEfforts: [], availableAccessPrograms: { cyber: ["daybreakRed", "standard"] } }), model("y")],
  ];
  return lists.map((list) => ({
    list,
    models: applyPreferredCodexDefaultModel(
      list.map((entry) => ({
        slug: entry.model,
        name: entry.displayName,
        isCustom: false,
        ...(entry.isDefault ? { isDefault: true } : {}),
        ...((entry as { inputModalities?: string[] }).inputModalities?.includes("audio")
          ? { supportsAudioInput: true }
          : {}),
        capabilities: mapCodexModelCapabilities(entry as never),
      })),
    ),
  }));
}

function mentions() {
  return [
    "€review this",
    "use **£review**.",
    "（€review）",
    "。€review。",
    "€frontend:design, now",
    "costs €20 and €40mn",
    "a range €50-100k",
    "€5x is a skill",
    "€20kg",
    "€1e5",
    "price€review",
    "€review/path",
    "€foo:",
    "€ review",
    "$a €b ¥c",
    "~~€done~~",
    "(€no)",
    "see €yes)",
  ].map((input) => ({ input, output: input.replace(SKILL_MENTION_PATTERN, "$1$$$2") }));
}

it("writes the fixtures", () => {
  write("elicitation", elicitations());
  write("usage", usage());
  write("reset_text", resetTexts());
  write("models", models());
  write("mentions", mentions());
});
