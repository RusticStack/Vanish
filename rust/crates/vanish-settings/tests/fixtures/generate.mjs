// Writes settings-patches.json and keybindings.json from the TypeScript functions:
//   VANISH_REPO=C:/path/to/repo node tests/fixtures/generate.mjs
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repo = process.env.VANISH_REPO ?? fileURLToPath(new URL("../../../../../", import.meta.url));
const load = (path) => import(pathToFileURL(join(repo, "packages", path)).href);
const contracts = await load("contracts/src/settings.ts");
const Schema = await load("contracts/node_modules/effect/dist/Schema.js");
const { DEFAULT_SERVER_SETTINGS } = contracts;
// Both as they are on the wire.
const encode = Schema.encodeSync(contracts.ServerSettings);
const decodePatch = Schema.decodeUnknownSync(contracts.ServerSettingsPatch);
const { applyServerSettingsPatch } = await load("shared/src/serverSettings.ts");
const keybindings = await load("shared/src/keybindings.ts");

const write = (name, value) =>
  writeFileSync(fileURLToPath(new URL(name, import.meta.url)), JSON.stringify(value, null, 1) + "\n");

const codex = { driver: "codex", enabled: true, config: {} };
// Applied one after the other.
const patches = [
  { enableProviderUpdateChecks: false, addProjectBaseDirectory: "~/code" },
  { providerInstances: { codex, work: { driver: "codex", config: { homePath: "~/w" } } } },
  { backgroundActivityProfile: "performance" },
  { automaticGitFetchInterval: 45000 },
  { backgroundActivity: { schemaVersion: 1, profile: "custom", baseProfile: "battery-saver", overrides: { pauseWhenOnBattery: false } } },
  { backgroundActivity: { overrides: { automaticGitFetchInterval: 0 } } },
  { providerHealthRefreshInterval: 900000 },
  { backgroundActivityProfile: "balanced" },
  { textGenerationModelSelection: { instanceId: "work", model: "gpt-x", options: [{ id: "effort", value: "low" }] } },
  { textGenerationModelSelection: { options: [{ id: "fast", value: true }] } },
  { textGenerationModelSelection: { options: [] } },
  { textGenerationModelSelection: { instanceId: "claudeAgent" } },
  { setModelFavorites: [{ provider: "codex", model: "a", favorite: true }, { provider: "work", model: "b", favorite: true }] },
  { setModelFavorites: [{ provider: "codex", model: "a", favorite: false }] },
  { setModelsHidden: [{ provider: "codex", model: "m1", hidden: true }, { provider: "codex", model: "m2", hidden: true }] },
  { setModelsHidden: [{ provider: "codex", model: "m1", hidden: false }] },
  { setProviderModelOrder: { provider: "codex", modelOrder: ["m2", "m1"] } },
  { setAgentMcpServerOff: { name: "git", off: true }, setMcpServerEager: { name: "db", eager: true } },
  { setAgentMcpServerOff: { name: "git", off: false } },
  { mcpServers: { db: { transport: { type: "stdio", command: "db", args: [], env: [] } } } },
  { mcpServers: { db: null } },
  { rememberCodexMcpToolApproval: { projectId: "p1", instanceId: "codex", server: "t3-code", tool: "t" } },
  { rememberCodexMcpToolApproval: { projectId: "p1", instanceId: "codex", server: "t3-code", tool: "t" } },
  { revokeCodexMcpToolApprovals: [{ projectId: "p1", instanceId: "codex", server: "t3-code", tool: "t" }] },
  { compactIdleThreads: true },
  { compactIdleThreads: false },
  { idleCompaction: "off" },
  { compactIdleThreads: false },
  { worktreesDirectory: "~/trees" },
  { worktreesDirectory: "/other" },
  { worktreesDirectory: "~/trees" },
  { storageCleanup: { worktreeAfterDays: 3 } },
  { worktreeCleanup: { mode: "custom", rules: { ...DEFAULT_SERVER_SETTINGS.storageCleanup, worktreeOnMerge: true } } },
  { worktreeCleanup: { mode: "off" } },
  { worktreeCleanup: null },
  { projectAutoPullOverrides: { p1: true } },
  { projectAgentBrowserAccessOverrides: { p1: false, p2: true } },
  { projectSettingsOverrides: { p1: { defaultAutoPull: false } } },
  { projectAutoPullOverrides: { p1: null } },
  { projectSettingsOverrides: { p3: { providerInstances: { codex: { enabled: false } } } } },
  { projectSettingsOverrides: { p3: { defaultAutoPull: true } } },
  { projectSettingsOverrides: { p3: null, p1: {} } },
  { sourceControlHosts: { github: { hosts: "github.com", tokens: { " GHE.Example ": "one" } } } },
  { sourceControlHosts: { github: { tokens: { "github.com": "two" } } } },
  { sourceControlHosts: { github: { tokens: {} } } },
  { usageModelAliases: { a: "b", c: "d" } },
  { usageModelAliases: { a: null } },
  { disabledSkills: ["codex:a", "codex:b"] },
  { disabledSkills: [] },
  { defaultModelSelection: { instanceId: "codex", model: "m" } },
  { defaultModelSelection: null },
  { removeProjectMcpServer: { projectId: "p9", name: "none" } },
];

let settings = DEFAULT_SERVER_SETTINGS;
let encoded = encode(settings);
const start = encoded;
const steps = [];
for (const patch of patches) {
  settings = applyServerSettingsPatch(settings, decodePatch(patch));
  const next = encode(settings);
  // Only the members that changed, to keep the file readable.
  const changed = Object.fromEntries(
    Object.entries(next).filter(([key, value]) => JSON.stringify(value) !== JSON.stringify(encoded[key])),
  );
  encoded = next;
  steps.push({ patch, changed });
}
write("settings-patches.json", { start, steps });

// Themes are not ported, so their shortcuts are not defaults.
const kept = (rule) => !/^(theme|appearance|themeEditor)\./.test(rule.command);
const keys = [
  "mod+k", "cmd+shift+K", "ctrl++", "mod+space", "esc", "option+Enter", " mod + j ", "+",
  "mod+", "mod++k", "a+b", "mod+a b", "shift+ctrl+alt+meta+mod+x", "control+-", "mod",
];
const conditions = [
  "a", "!a", "a && b || c", "a || b && !c", "!(a || b) && !!c", "((a))", "a &&", "(a", "a b",
  "a & b", "", "1a", "a.b-c_d", "!".repeat(64) + "a", "!".repeat(65) + "a",
  "(".repeat(65) + "a" + ")".repeat(65), "(".repeat(66) + "a" + ")".repeat(66),
];
const rules = [
  ...keys.map((key) => ({ key, command: "chat.new" })),
  ...conditions.map((when) => ({ key: "mod+k", command: "script.lint.run", when })),
];
write("keybindings.json", {
  defaults: keybindings.DEFAULT_KEYBINDINGS.filter(kept),
  resolvedDefaults: keybindings.DEFAULT_RESOLVED_KEYBINDINGS.filter(kept),
  compiled: rules.map((rule) => ({ rule, resolved: keybindings.compileResolvedKeybindingRule(rule) })),
});
