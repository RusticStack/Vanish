// Writes pure.json: what the TypeScript functions this crate replaces answer.
//
// Run from a checkout with node_modules, with a temporary copy of this file in apps/server:
//   cp rust/crates/vanish-providers/tests/fixtures/generate.ts apps/server/zz-vanish-providers.ts
//   node apps/server/zz-vanish-providers.ts <output file>; rm apps/server/zz-vanish-providers.ts
//
// Only pure functions: nothing starts a program, reads a home folder or uses a network.
import * as NodeFS from "node:fs";

import { providerModelsFromSettings } from "@t3tools/provider-core/server/snapshotProbe";
import { compareSemverVersions } from "@t3tools/shared/semver";

import { compileClaudeModelSelection } from "./src/claudeModelOptions.ts";
import * as Claude from "./src/provider/ClaudeModelCatalog.ts";
import { applyCodexModelCatalog } from "./src/provider/codexModelCatalog.ts";
import { BUNDLED_MODEL_MANIFEST, resolveProviderCatalog } from "./src/provider/ModelManifest.ts";
import { resolveProviderCompatibility } from "./src/provider/providerCompatibility.ts";
import { mergeProviderSnapshot, upsertProviderWorkspaceSnapshot } from "./src/provider/ProviderRegistry.ts";
import { hydrateCachedProvider, orderProviderSnapshots } from "./src/provider/providerStatusCache.ts";

const cases: Array<{ fn: string; input: unknown; output: unknown }> = [];
const record = (fn: string, input: unknown, output: unknown) =>
  cases.push({ fn, input: structuredClone(input), output: output === undefined ? null : JSON.parse(JSON.stringify(output)) });

const NOW = "2026-11-12T10:00:00.000Z";
const now = Date.parse(NOW);
const catalogOf = (driver: string, at = now) =>
  resolveProviderCatalog(BUNDLED_MODEL_MANIFEST, driver as never, at) ?? undefined;

// ---------------------------------------------------------------- versions
for (const [a, b] of [
  ["1.2.3", "1.2.3"], ["1.2", "1.2.0"], ["v1.2.3", "1.2.4"], ["1.2.3-alpha", "1.2.3"],
  ["1.2.3-alpha.2", "1.2.3-alpha.10"], ["1.2.3-alpha.x", "1.2.3-alpha.1"], ["2.0.0+b1", "2.0.0+b2"],
  ["1.2.3-rc-1", "1.2.3-rc-2"], ["10.0.0", "9.9.9"],
]) record("compare", [a, b], Math.sign(compareSemverVersions(a!, b!)));

for (const driver of ["codex", "claudeAgent", "antigravity"])
  for (const version of [null, "0.148.9", "0.149.0", "0.156.0", "v0.177.3", "0.177.3-alpha.1", "2.1.110", "2.1.111", "2.1.280", "2.1.301",
    "1.5.0", "1.5.1", "2.0.0", "agy_acp_server_1.5.22-beta.1", "1.5.22-rc1", "abc"])
    record("rate", { driver, version }, resolveProviderCompatibility(BUNDLED_MODEL_MANIFEST.compatibility, driver as never, version));

// ---------------------------------------------------------------- Claude
const effort = (options: unknown[], extra = {}) => ({ id: "effort", label: "Reasoning", type: "select", options, ...extra });
const customSets: Record<string, unknown[]> = {
  none: [],
  plain: ["my-model", " my-model ", "", "opus"],
  named: [{ slug: "claude-opus-5-6", name: "Mine" }, { slug: "gw/model", name: "Gateway" }, { slug: "haiku" }],
  capable: [
    { slug: "sonnet", name: "My Sonnet", capabilities: { optionDescriptors: [effort([{ id: "high", label: "High" }, { id: "ultracode", label: "Ultracode", isDefault: true }])] } },
    { slug: "deep", capabilities: { optionDescriptors: [effort([{ id: "low", label: "Low", isDefault: true }, { id: "xhigh", label: "XH" }, { id: "ultracode", label: "U" }], { currentValue: "ultracode" })] } },
    { slug: "bare", capabilities: {} },
  ],
};
const claudeCatalog = (custom: unknown[]) =>
  Claude.scopeClaudeModelCatalog(Claude.resolveClaudeModelCatalog(catalogOf("claudeAgent")), custom as never);
const reports: Record<string, unknown[]> = {
  own: [
    { value: "default", displayName: "Default (recommended)", description: "" },
    { value: "opus", displayName: "Opus", description: "", resolvedModel: "claude-opus-5-6", supportsEffort: true, supportedEffortLevels: ["low", "high"] },
    { value: "sonnet[1m]", displayName: "Sonnet (1M)", description: "", resolvedModel: "claude-sonnet-5-6[1m]" },
  ],
  gateway: [
    { value: "vendor/big", displayName: "Big", description: "", supportsEffort: true, supportedEffortLevels: ["low", "medium", "xhigh", "odd"] },
    { value: "vendor/big[1m]", displayName: "Big 1M", description: "" },
    { value: "plain", displayName: "", description: "", supportsEffort: false, supportedEffortLevels: ["low"] },
    { value: "sonnet", displayName: "Sonnet", description: "", resolvedModel: "vendor/routed" },
    { value: "vendor/routed", displayName: "Routed nicely", description: "" },
    { value: "haiku", displayName: "Haiku", description: "", resolvedModel: "claude-haiku-4-5-20251001" },
    { value: "my-model", displayName: "Mine", description: "", resolvedModel: "my-model" },
  ],
  bedrock: [
    { value: "opus", displayName: "Opus", description: "", resolvedModel: "us.anthropic.claude-opus-4-6-v1" },
    { value: "sonnet", displayName: "Sonnet", description: "", resolvedModel: "anthropic.claude-sonnet-4-6-v1:0[1m]" },
    { value: "claude-haiku-4-5@20251001", displayName: "Haiku", description: "" },
    { value: "fable", displayName: "Fable", description: "", resolvedModel: "arn:aws:other" },
  ],
};
for (const custom of Object.values(customSets)) {
  const catalog = claudeCatalog(custom);
  for (const version of [null, "2.1.100", "2.1.280", "2.1.301"]) {
    record("claude.models", { custom, version, now: NOW },
      providerModelsFromSettings(Claude.resolveClaudeModelsForVersion(catalog, version), custom as never, { optionDescriptors: [] }));
  }
  for (const reported of Object.values(reports)) {
    record("claude.reported", { custom, reported }, Claude.claudeReportedModels(catalog, custom as never, reported as never));
    const routed = Claude.withClaudeCodeModelRoutes(catalog, reported as never);
    record("claude.routes", { custom, reported },
      Object.fromEntries(routed.models.map((m) => [m.model.slug, compileClaudeModelSelection({ instanceId: "claudeAgent", model: m.model.slug } as never, routed).apiModelId])));
  }
}
{
  const catalog = claudeCatalog([]);
  for (const version of [null, "2.1.100", "2.1.279", "2.1.280", "2.1.301"]) {
    record("claude.updateRequired", { version, now: NOW }, Claude.resolveClaudeUpdateRequiredModels(catalog, version));
    for (const latest of [undefined, "2.1.200", "2.1.400"])
      record("claude.upgradeMessage", { version, latest: latest ?? null },
        Claude.formatClaudeVersionUpgradeMessage(catalog, version, latest ? { latestVersion: latest, updateCommand: null } : undefined));
  }
  for (const id of ["claude-opus-4-5-20251101", "claude-opus-5-6", "opus", "other-20251101", "x"])
    record("claude.reportedSlug", id, Claude.resolveClaudeReportedModelSlug(catalog, id));
}
const optionSets: unknown[] = [
  undefined, [],
  ...["low", "high", "xhigh", "max", "ultracode", "ultrathink", " high ", "none"].map((value) => [{ id: "effort", value }]),
  [{ id: "fastMode", value: true }], [{ id: "thinking", value: false }], [{ id: "ultracode", value: true }],
  [{ id: "effort", value: "ultracode" }, { id: "ultracode", value: false }],
  [{ id: "contextWindow", value: "1m" }], [{ id: "contextWindow", value: "200k" }, { id: "effort", value: "max" }],
];
for (const custom of [customSets.none!, customSets.capable!]) {
  const catalog = claudeCatalog(custom);
  const slugs = [...catalog.models.map((m) => m.model.slug), "opus", "Claude-Opus-4.6", "unknown", "haiku[1m]"];
  for (const model of slugs)
    for (const options of optionSets) {
      const selection = { instanceId: "claudeAgent", model, ...(options ? { options } : {}) } as never;
      const { queryIdentity: _identity, ...compiled } = compileClaudeModelSelection(selection, catalog);
      record("claude.compile", { custom, model, options: options ?? [] },
        { ...compiled, contextWindow: Claude.resolveClaudeCatalogContextWindowTokens(catalog, selection) ?? null });
    }
}

// ---------------------------------------------------------------- Codex
const model = (slug: string, extra = {}) => ({ slug, name: slug, isCustom: false, capabilities: null, ...extra });
const codexLists = [
  [],
  [model("gpt-6.2-sol", { isDefault: true, aliases: ["best"] }), model("gpt-6.1-terra"), model("gpt-old", { isLegacy: true })],
  [model("gpt-6.3-astra", { aliases: ["a"] }), model("gpt-6.2-sol", { isDefault: true, aliases: ["a", "b"] })],
  [model("openai.gpt-6.3-astra"), model("openai.gpt-6.2-sol", { isDefault: true })],
  [model("gpt-6.3-astra", { isDefault: true }), model("mine", { isCustom: true, isLegacy: true })],
];
for (const models of codexLists)
  for (const version of [null, "0.170.0", "0.177.3", "v0.177.3-alpha.1", "odd"]) {
    const draft = applyCodexModelCatalog({ models, version } as never, catalogOf("codex"));
    record("codex.models", { models, version, now: NOW }, { models: draft.models, updateRequired: draft.updateRequiredModels ?? [] });
  }
for (const custom of Object.values(customSets))
  record("withCustom", { models: codexLists[1], custom }, providerModelsFromSettings(codexLists[1] as never, custom as never, null));

// ---------------------------------------------------------------- snapshots
const provider = (extra: Record<string, unknown> = {}) => ({
  instanceId: "work", driver: "codex", displayName: "Codex", enabled: true, installed: true, version: "1.0.0",
  status: "ready", auth: { status: "authenticated" }, checkedAt: "2026-11-12T09:00:00.000Z",
  models: [], slashCommands: [], skills: [], ...extra,
});
const opt = (currentValue?: string) => ({ optionDescriptors: [effort([{ id: "low", label: "L" }, { id: "high", label: "H" }], currentValue ? { currentValue } : {})] });
const known = [model("a", { isDefault: true, aliases: ["x"], capabilities: opt("high") }), model("b"), model("c", { isCustom: true })];
const lists = [[], [model("a", { capabilities: opt() })], [model("a", { aliases: ["y"] }), model("d")], [model("d", { isDefault: true }), model("a", { capabilities: opt("low") })]];
const states = [
  { status: "ready" }, { status: "warning" }, { status: "error", message: "bad" }, { status: "warning", installed: false },
  { status: "error", installed: false }, { status: "disabled", enabled: false },
  { status: "error", auth: { status: "unauthenticated" } }, { status: "warning", auth: { status: "unknown" }, message: "not checked" },
  { status: "ready", modelsIncomplete: true }, { status: "ready", updateRequiredModels: [{ slug: "b", name: "b", minVersion: "9.0.0" }] },
];
const folder = (cwd: string, extra = {}) => ({ cwd, checkedAt: "2026-11-12T08:00:00.000Z", slashCommands: [], skills: [], ...extra });
for (const driver of ["codex", "claudeAgent", "antigravity", "devReplay"])
  for (const state of states)
    for (const models of lists)
      for (const previous of [{}, { status: "error", modelsRetained: true, auth: { status: "unknown" } }]) {
        const before = provider({ driver, models: known, workspaceSnapshots: [folder("/p")], ...previous });
        const after = provider({ driver, models, checkedAt: state.status === "error" ? "2026-11-12T09:00:00.000Z" : "2026-11-12T10:00:00.000Z", ...state });
        record("merge", { previous: before, next: after }, mergeProviderSnapshot(before as never, after as never));
      }
for (const next of [
  { workspaceSnapshots: [folder("/p", { skills: [] }), folder("/q")] },
  { workspaceSnapshots: [folder("/q")], auth: { status: "unauthenticated" } },
  { auth: { status: "authenticated", subscriptionSharing: true } },
  { driver: "antigravity", status: "warning", auth: { status: "unknown", type: "gemini-api-key" } },
  { workspaceRescannedAt: "2026-11-12T11:00:00.000Z" },
]) {
  const before = provider({ workspaceSnapshots: [folder("/p", { modelsPending: true }), folder("/r")], workspaceRescannedAt: "2026-11-12T07:00:00.000Z",
    ...("driver" in next ? { driver: next.driver, auth: { status: "authenticated", type: "oauth-personal", label: "Google account" } } : {}) });
  const after = provider(next);
  record("merge", { previous: before, next: after }, mergeProviderSnapshot(before as never, after as never));
}
record("merge", { previous: null, next: provider() }, mergeProviderSnapshot(undefined, provider() as never));

for (const [cached, fallback] of [
  [{ message: "old", models: known, slashCommands: [{ name: "x" }] }, { status: "warning", installed: false, version: null, message: "Checking", models: [model("a"), model("z", { isCustom: true })] }],
  [{ instanceId: "other" }, {}], [{ enabled: false }, {}], [{}, { enabled: false }],
  [{ auth: { status: "authenticated", subscriptionSharing: true } }, {}],
  [{ auth: { status: "authenticated", subscriptionSharing: true }, models: [model("v", { supportsAudioInput: true })] }, { auth: { status: "unknown", subscriptionSharing: true } }],
]) {
  const input = { cachedProvider: provider(cached), fallbackProvider: provider(fallback) };
  record("hydrate", input, hydrateCachedProvider(input as never));
}
const unordered = [["zed", "z", "Z"], ["devReplay", "r", "Replay"], ["antigravity", "g", "Anti"], ["claudeAgent", "c2", "work"], ["claudeAgent", "c1", "Work"],
  ["claudeAgent", "c3", "Claude"], ["codex", "b", "Codex"], ["codex", "a", "Codex"], ["codex", "A", "Codex"], ["codex", "a_1", "Codex"], ["codex", "a-1", "Codex"]]
  .map(([driver, instanceId, displayName]) => provider({ driver, instanceId, displayName }));
record("order", unordered, orderProviderSnapshots(unordered as never).map((p) => p.instanceId));

for (const scan of [
  { slashCommands: [{ name: "n" }], skills: [] }, { slashCommands: [], slashCommandsPending: true, skills: [] },
  { slashCommands: [], skills: [], workspaceModels: [model("w")] }, { slashCommands: [], skills: [], workspaceModelsPending: true },
  { slashCommands: [], skills: [], optionDescriptors: [effort([])] },
])
  for (const [cwd, fallbackCwd] of [["/p", undefined], ["/p", "/f"], ["/new", undefined]] as const) {
    const before = provider({ workspaceSnapshots: [folder("/p", { slashCommands: [{ name: "old" }], models: [model("m")], optionDescriptors: [effort([], { currentValue: "q" })] }),
      ...Array.from({ length: 15 }, (_, i) => folder(`/${i}`))] });
    const scanned = { checkedAt: NOW, ...scan };
    record("workspace", { provider: before, cwd, fallbackCwd: fallbackCwd ?? null, scan: scanned },
      upsertProviderWorkspaceSnapshot(before as never, cwd, scanned as never, fallbackCwd));
  }

NodeFS.writeFileSync(process.argv[2]!, cases.map((entry) => JSON.stringify(entry)).join("\n") + "\n");
console.log(cases.length, "cases");
