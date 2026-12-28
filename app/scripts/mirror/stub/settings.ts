// Stands in for ext/vanish-native/src/settings*.rs. The settings work here as in Rust; the other
// modules only exist: the pages use the invented ones of features/settings/fixture.ts.
export * from "./settings-types";
import type { BackgroundRules, LicensesModule, ArchiveModule, ProjectActionsModule, ProjectDetailsModule, ServerDiagnosticsModule, ServerInfoModule, TasksModule, McpModule, KeybindingsModule, CleanupModule, SettingsFileModule, FontsModule, SourceControlModule, ModelChoicesModule, SampleServer, ServerSettingsModule, Setting, SettingsScope } from "./settings-types";
import { defaults } from "./defaults";

const projectKeys = new Set(["worktreeCleanup", "defaultModelSelection", "defaultRuntimeMode", "defaultThreadEnvMode", "newWorktreesStartFromOrigin", "worktreeSubmodules", "defaultAutoPull", "defaultProjectScripts", "enableAgentBrowserAccess", "enableAgentDeviceAccess", "textGenerationModelSelection", "threadTitleInstructions", "sourceControlWriterModelSelection", "sourceControlWritingStyle", "branchNamingMode", "branchNamePrefix", "branchNameInstructions", "sidebarAutoSettleOnMerge", "sidebarAutoSettleAfterDays", "sidebarAutoSettleKeepPullRequests", "continueThreadsAfterServerUpdate", "responseStreamingMode", "mcpServers", "disabledSkills", "storageCleanup.worktreeOnDelete", "storageCleanup.worktreeOnMerge", "storageCleanup.worktreeAfterDays", "storageCleanup.worktreeSettledAfterDays", "storageCleanup.worktreeUnchanged", "storageCleanup.worktreeKeepWhen"]);
let servers: SampleServer[] = [{ server: "local", settings: {}, away: false }];
const own = new Map<string, unknown>(), over = new Map<string, unknown>(), waiting = new Map<string, "waiting" | "failed">();
type Watcher = { scope: SettingsScope; path: string; held: string; listener: (setting: Setting | null) => void };
const watchers = new Set<Watcher>();
const at = (value: any, path: string) => { const dot = path.indexOf("."); if (dot < 0) return value?.[path]; return value?.[path.slice(0, dot)]?.[path.slice(dot + 1)]; };
const named = ["disabledSkills", "disabledAgentMcpServers"];
const base = (path: string) => { const dot = path.indexOf("."); if (dot > 0 && named.includes(path.slice(0, dot))) return defaults[path.slice(0, dot)].includes(path.slice(dot + 1)); return at(defaults, path) ?? null; };
const serverValue = (server: SampleServer, path: string) => { const key = server.server + "/" + path; if (own.has(key)) return own.get(key); const given = at(server.settings, path); return given === undefined ? base(path) : given; };
const projectAt = (key: string) => { const [server, project] = key.split("/"); return { server: server!, project: project! }; };
function read(scope: SettingsScope, path: string): Setting | null {
  const group = scope.server ? servers.filter((server) => server.server === scope.server) : servers;
  if (group.length === 0) return null;
  const values = group.map((server) => serverValue(server, path)), text = JSON.stringify(values[0]);
  const root = path.split(".")[0]!;
  const allowed = projectKeys.has(path) || projectKeys.has(root) && root !== "storageCleanup";
  const saveOf = (key: string) => waiting.get(key) ?? "saved";
  const error = (save: string) => (save === "failed" ? group.find((server) => server.refuses)?.refuses : null);
  if (scope.project) {
    const key = scope.server + "/" + scope.project + "/" + path;
    const mine = allowed && over.has(key), save = saveOf(key);
    return { value: mine ? over.get(key) : values[0], source: mine ? "project" : text === JSON.stringify(base(path)) ? "builtIn" : "server", mixed: false, serverOnly: !allowed, save, error: error(save), projects: [] };
  }
  const projects = [...over.keys()].filter((key) => key.endsWith("/" + path) && group.some((server) => key.startsWith(server.server + "/"))).map(projectAt);
  const save = group.map((server) => saveOf(server.server + "/" + path)).find((stage) => stage !== "saved") ?? "saved";
  return { value: values[0], source: text === JSON.stringify(base(path)) ? "builtIn" : "server", mixed: values.some((value) => JSON.stringify(value) !== text), serverOnly: false, save, error: error(save), projects };
}
const post = () => { for (const watcher of watchers) { const now = read(watcher.scope, watcher.path), text = JSON.stringify(now); if (text !== watcher.held) { watcher.held = text; queueMicrotask(() => watcher.listener(now)); } } };
function write(scope: SettingsScope, path: string, value: unknown) {
  const group = scope.server ? servers.filter((server) => server.server === scope.server) : servers;
  for (const server of group) {
    const key = scope.project ? server.server + "/" + scope.project + "/" + path : server.server + "/" + path;
    const store = scope.project ? over : own;
    if (value === undefined) store.delete(key); else store.set(key, value);
    if (value === undefined && !scope.project) own.set(key, base(path));
    if (server.away) waiting.set(key, "waiting"); else if (server.refuses) waiting.set(key, "failed"); else waiting.delete(key);
  }
  post();
}
export const ServerSettings: ServerSettingsModule = {
  backgroundRules(value) {
    const { profile, baseProfile, overrides } = value as { profile: string; baseProfile?: string; overrides: Partial<BackgroundRules> };
    const preset = profile === "custom" ? baseProfile : profile;
    const fast = preset === "performance", saving = preset === "battery-saver";
    return {
      automaticGitFetchInterval: fast ? 15_000 : saving ? 0 : defaults.automaticGitFetchInterval,
      providerHealthRefreshInterval: fast ? 60_000 : saving ? 900_000 : defaults.providerHealthRefreshInterval,
      pauseWhenHostLocked: true,
      pauseWhenHostLowPower: !fast,
      pauseWhenClientLowPower: !fast,
      pauseWhenOnBattery: saving,
      ...(profile === "custom" ? overrides : {}),
    };
  },
  now: read,
  onChange(scope, path, listener) { const now = read(scope, path); const watcher = { scope, path, held: JSON.stringify(now), listener }; watchers.add(watcher); queueMicrotask(() => listener(now)); return () => watchers.delete(watcher); },
  layers(scope, path) { const layers = [{ source: "builtIn" as const, value: base(path) }] as { source: "builtIn" | "server" | "project"; value: unknown }[]; const server = servers.find((entry) => entry.server === scope.server) ?? servers[0]!; const value = serverValue(server, path); if (JSON.stringify(value) !== JSON.stringify(base(path))) layers.push({ source: "server", value }); const key = scope.server + "/" + scope.project + "/" + path; if (over.has(key)) layers.push({ source: "project", value: over.get(key) }); return layers; },
  follow() {}, set: write, reset: (scope, path) => write(scope, path, undefined),
  retry: (scope, path) => write(scope, path, read(scope, path)!.value),
  discard(scope, path) { for (const map of [own, over, waiting]) for (const key of [...map.keys()]) if (key.endsWith("/" + path)) map.delete(key); post(); },
  sample(next) { servers = next; own.clear(); over.clear(); waiting.clear(); post(); },
};

const missing = (name: string) => new Proxy({}, { get: () => { throw new Error(name + " is not in the stand-in"); } });
export const Fonts = missing("Fonts") as FontsModule;
export const ModelChoices = missing("ModelChoices") as ModelChoicesModule;
export const SourceControl = missing("SourceControl") as SourceControlModule;
export const Cleanup = missing("Cleanup") as CleanupModule;
export const SettingsFile = missing("SettingsFile") as SettingsFileModule;
export const Keybindings = missing("Keybindings") as KeybindingsModule;
export const Mcp = missing("Mcp") as McpModule;
export const Tasks = missing("Tasks") as TasksModule;
export const ServerDiagnostics = missing("ServerDiagnostics") as ServerDiagnosticsModule;
export const ServerInfo = missing("ServerInfo") as ServerInfoModule;
export const ProjectDetails = missing("ProjectDetails") as ProjectDetailsModule;
export const ProjectActions = missing("ProjectActions") as ProjectActionsModule;
export const Archive = missing("Archive") as ArchiveModule;
export const Licenses = missing("Licenses") as LicensesModule;
