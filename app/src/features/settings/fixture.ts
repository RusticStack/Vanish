// Invented answers for the pages, for tests and pictures. Nothing here reads the computer.
import type { CleanupRun, CleanupState, KeybindingsState, KeyRule, ModelChoice, SampleServer, ServerService, SettingsFileFault, SourceControlState } from "vanish-native";
import { APP_KEYBINDINGS, DEFAULT_KEYBINDINGS } from "../../shell/api";
import type { SettingsData } from "./source";
import { fixtureDiagnostics, type DiagnosticsScenario } from "./diagnostics/fixture";
import { fixtureArchive, fixtureLicenses, type ArchiveScenario } from "./archive-fixture";
import { fixtureProjects, type ProjectsScenario } from "./projects/fixture";
import { fixtureTasks, type TasksScenario } from "./scheduled/fixture";
import { fixtureMcp, type McpScenario } from "./tools/fixture";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

/** One value for each server, with its listeners. */
function perServer<T>(first: (server: string) => T) {
  const values = new Map<string, T>();
  const listeners = new Set<{ server: string; listener: (value: T) => void }>();
  const now = (server: string) => {
    if (!values.has(server)) values.set(server, first(server));
    return values.get(server) as T;
  };
  return {
    now,
    onChange(server: string, listener: (value: T) => void) {
      const entry = { server, listener };
      listeners.add(entry);
      return () => {
        listeners.delete(entry);
      };
    },
    put(server: string, value: T) {
      values.set(server, value);
      for (const entry of listeners) if (entry.server === server) entry.listener(value);
    },
  };
}

const effort = (...ids: string[]) => ({
  id: "effort",
  label: "Effort",
  toggle: false,
  choices: ids.map((id) => ({ id, label: id === "xhigh" ? "Extra high" : id[0]!.toUpperCase() + id.slice(1) })),
  defaultValue: "medium",
});
const fast = { id: "fastMode", label: "Fast mode", toggle: true, choices: [], defaultValue: "false" };

const models: ModelChoice[] = [
  { instanceId: "claudeAgent", account: "Claude", model: "claude-opus-5-5", name: "Claude Opus 5.5", options: [effort("low", "medium", "high", "xhigh"), fast], writes: true, problem: null },
  { instanceId: "claudeAgent", account: "Claude", model: "claude-sonnet-5", name: "Claude Sonnet 5", options: [effort("low", "medium", "high")], writes: true, problem: null },
  { instanceId: "claudeAgent", account: "Claude", model: "claude-haiku-5", name: "Claude Haiku 5", options: [], writes: true, problem: null },
  { instanceId: "codex", account: "Codex", model: "gpt-6.1-codex", name: "GPT-6.1 Codex", options: [effort("low", "medium", "high", "xhigh"), fast], writes: true, problem: null },
  { instanceId: "codex", account: "Codex", model: "gpt-6-luna", name: "GPT-6 Luna", options: [{ ...effort("low", "medium", "high"), id: "reasoningEffort" }], writes: true, problem: null },
  { instanceId: "antigravity", account: "Antigravity", model: "gemini-3.4-pro", name: "Gemini 3.4 Pro", options: [], writes: false, problem: "Not signed in" },
];

const accounts: SourceControlState = {
  providers: [
    { cli: "GitHub CLI", version: "2.83.1", host: "github.com", title: "Signed in as octocat", ok: true },
    { cli: "Gitea CLI", version: "2.3.0", host: "https://code.example.org", title: "Signed in as ada", ok: true, command: "gt auth login --host https://code.example.org" },
    { cli: "Gitea CLI", version: "2.3.0", host: "https://forge.example.org:3443/Team", title: "Signed in as lin", ok: true, command: "gt auth login --host https://forge.example.org:3443/Team" },
  ],
};

const run = (now: number): CleanupRun => ({
  finishedAt: now - 3 * HOUR,
  removed: 3,
  kept: 1,
  failed: 1,
  bytesFreed: 1_843_000_000,
  omitted: 0,
  entries: [
    { key: "0", outcome: "removed", name: "fix-login-redirect", reason: "The thread was inactive for 30 days.", path: "C:\\worktrees\\storefront\\fix-login-redirect", thread: "Fix the login redirect", bytes: 1_402_000_000, files: null },
    { key: "1", outcome: "kept", name: "new-checkout", reason: "It has files that are not committed.", path: "C:\\worktrees\\storefront\\new-checkout", thread: "New checkout page", bytes: 611_000_000, files: null },
    { key: "2", outcome: "failed", name: "spike-search", reason: "A program is using the folder.", path: "C:\\worktrees\\storefront\\spike-search", thread: null, bytes: null, files: null },
    { key: "3", outcome: "removed", name: "Browser artifacts", reason: "Older than 30 days.", path: null, thread: null, bytes: 420_000_000, files: 212 },
    { key: "4", outcome: "removed", name: "Rotated logs", reason: "Older than 30 days.", path: null, thread: null, bytes: 21_000_000, files: 9 },
  ],
});

export interface SettingsScenario {
  /** What the servers have set. The default is one server with nothing set. */
  servers?: SampleServer[];
  /** Answers one after another; a text is a failure. The last one stays. */
  sourceControl?: (SourceControlState | string)[];
  /** What a server says to every change of a shortcut. */
  keybindingsFail?: string;
  settingsFile?: SettingsFileFault;
  mcp?: McpScenario;
  tasks?: TasksScenario;
  diagnostics?: DiagnosticsScenario;
  projects?: ProjectsScenario;
  archive?: ArchiveScenario;
  /** Whether the servers start with their computers. */
  service?: ServerService;
  serviceFails?: string;
}

const sameRule = (a: KeyRule, b: KeyRule) => a.command === b.command && a.keys === b.keys && (a.when ?? "") === (b.when ?? "");

const serverRules = (): KeyRule[] => [
  ...DEFAULT_KEYBINDINGS.filter((rule) => !APP_KEYBINDINGS.includes(rule) && rule.command !== "thread.pin").map((rule) => ({ ...rule, when: rule.when ?? null })),
  { command: "thread.pin", keys: "alt+p", when: "!terminalFocus" },
];

export function fixtureSettings(scenario: SettingsScenario = {}): SettingsData {
  const sourceControl = [...(scenario.sourceControl ?? [accounts])];
  const cleanup = perServer<CleanupState | null>(() => ({ last: run(Date.now()) }));
  const settingsFile = perServer<SettingsFileFault | null>(() => scenario.settingsFile ?? null);
  const keybindings = perServer<KeybindingsState | null>(() => ({ rules: serverRules(), problems: [] }));
  const changeKeys = async (server: string, change: (rules: KeyRule[]) => KeyRule[]) => {
    await wait(20);
    if (scenario.keybindingsFail) throw new Error(scenario.keybindingsFail);
    const now = keybindings.now(server)!;
    keybindings.put(server, { ...now, rules: change(now.rules) });
  };
  const services = perServer<ServerService>(() => scenario.service ?? { state: "off" });
  const service = {
    async service(server: string) {
      await wait(20);
      return services.now(server);
    },
    async setService(server: string, enabled: boolean) {
      await wait(20);
      if (scenario.serviceFails) throw new Error(scenario.serviceFails);
      services.put(server, { state: enabled ? "on" : "off" });
      return services.now(server);
    },
  };
  return {
    ServerDiagnostics: fixtureDiagnostics(scenario.diagnostics),
    ServerInfo: { now: () => ({ version: "0.1.0", system: "Windows x64", logs: "C:\\Users\\sam\\.vanish\\userdata\\logs" }), onChange: () => () => {}, ...service },
    ...fixtureProjects(scenario.projects),
    Archive: fixtureArchive(scenario.archive),
    Licenses: fixtureLicenses(),
    Mcp: fixtureMcp(scenario.mcp),
    Tasks: fixtureTasks(scenario.tasks),
    Keybindings: {
      ...keybindings,
      inUse: () => null,
      onInUse: () => () => {},
      save: (server, rule, replaces) => changeKeys(server, (rules) => [...rules.filter((entry) => !(replaces && sameRule(entry, replaces))), rule]),
      remove: (server, rule) => changeKeys(server, (rules) => rules.filter((entry) => !sameRule(entry, rule))),
      open: () => wait(20),
    },
    Fonts: {
      installed: async () =>
        [["Arial", false], ["Cascadia Mono", true], ["Consolas", true], ["Georgia", false], ["Segoe UI", false], ["Verdana", false]].map(([family, monospace]) => ({
          family: family as string,
          monospace: monospace as boolean,
        })),
    },
    ModelChoices: perServer(() => models),
    SourceControl: {
      async check() {
        await wait(20);
        const answer = sourceControl.length > 1 ? sourceControl.shift()! : sourceControl[0]!;
        if (typeof answer === "string") throw new Error(answer);
        return answer;
      },
    },
    Cleanup: {
      ...cleanup,
      async run(server) {
        await wait(20);
        cleanup.put(server, { last: { finishedAt: Date.now(), removed: 0, kept: 1, failed: 0, bytesFreed: 0, omitted: 0, entries: run(Date.now()).entries.slice(1, 2) } });
      },
    },
    SettingsFile: { ...settingsFile, open: () => wait(20) },
  };
}
