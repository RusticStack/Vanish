// What ext/vanish-native/src/settings*.rs gives TSX. Keep it in step with the Rust side.
import type { SidebarGrouping, SidebarGroupingRule } from "./sidebar";

export interface SettingsScope { server?: string | null; project?: string | null }
export type ValueSource = "builtIn" | "server" | "projectFile" | "project";
type SaveStage = "saved" | "saving" | "waiting" | "failed";
interface ProjectAt { server: string; project: string }
export interface Setting { value: unknown; source: ValueSource; mixed: boolean; serverOnly: boolean; save: SaveStage; error?: string | null; projects: ProjectAt[] }
interface Layer { source: ValueSource; value: unknown }
export interface SampleServer { server: string; settings: unknown; away: boolean; refuses?: string | null }
export interface BackgroundRules {
  automaticGitFetchInterval: number;
  providerHealthRefreshInterval: number;
  pauseWhenHostLocked: boolean;
  pauseWhenHostLowPower: boolean;
  pauseWhenClientLowPower: boolean;
  pauseWhenOnBattery: boolean;
}
export interface ServerSettingsModule {
  backgroundRules(value: unknown): BackgroundRules;
  now(scope: SettingsScope, path: string): Setting | null;
  onChange(scope: SettingsScope, path: string, listener: (setting: Setting | null) => void): () => void;
  layers(scope: SettingsScope, path: string): Layer[];
  follow(): void;
  set(scope: SettingsScope, path: string, value: unknown): void;
  reset(scope: SettingsScope, path: string): void;
  retry(scope: SettingsScope, path: string): void;
  discard(scope: SettingsScope, path: string): void;
  sample(servers: SampleServer[]): void;
}

export interface InstalledFont { family: string; monospace: boolean }
export interface FontsModule { installed(): Promise<InstalledFont[]> }

interface ModelValue { id: string; label: string }
interface ModelOption { id: string; label: string; toggle: boolean; choices: ModelValue[]; defaultValue?: string | null }
export interface ModelChoice { instanceId: string; account: string; model: string; name: string; options: ModelOption[]; writes: boolean; problem?: string | null }
export interface ModelChoicesModule {
  now(server: string): ModelChoice[];
  onChange(server: string, listener: (models: ModelChoice[]) => void): () => void;
}

export interface SourceControlAccount { cli: string; version?: string | null; host?: string | null; title: string; detail?: string | null; ok: boolean; command?: string | null }
export interface SourceControlState { gitMissing?: string | null; providers: SourceControlAccount[] }
export interface SourceControlModule { check(server: string): Promise<SourceControlState> }

export interface KeyRule { command: string; keys: string; when?: string | null }
export interface KeybindingsState { rules: KeyRule[]; problems: string[] }
export interface KeybindingsModule {
  inUse(): KeyRule[] | null;
  onInUse(listener: (rules: KeyRule[] | null) => void): () => void;
  now(server: string): KeybindingsState | null;
  onChange(server: string, listener: (state: KeybindingsState | null) => void): () => void;
  save(server: string, rule: KeyRule, replaces: KeyRule | null): Promise<void>;
  remove(server: string, rule: KeyRule): Promise<void>;
  open(server: string): Promise<void>;
}

type CleanupOutcome = "removed" | "kept" | "failed";
export interface CleanupEntry { key: string; outcome: CleanupOutcome; name: string; reason: string; path?: string | null; thread?: string | null; bytes?: number | null; files?: number | null }
export interface CleanupRun { finishedAt: number; removed: number; kept: number; failed: number; bytesFreed: number; omitted: number; entries: CleanupEntry[] }
export interface CleanupState { last?: CleanupRun | null }
export interface CleanupModule {
  now(server: string): CleanupState | null;
  onChange(server: string, listener: (state: CleanupState | null) => void): () => void;
  run(server: string): Promise<void>;
}

export interface SettingsFileFault { path: string; message: string }
export interface SettingsFileModule {
  now(server: string): SettingsFileFault | null;
  onChange(server: string, listener: (fault: SettingsFileFault | null) => void): () => void;
  open(server: string): Promise<void>;
}

type McpGroup = "signedIn" | "needsSignIn" | "other";
export type McpTone = "ready" | "muted" | "warning" | "error";
interface McpNote { label: string; detail: string; tone: McpTone }
export interface McpServerRow { name: string; address: string; command: boolean; group: McpGroup; note?: McpNote | null; canSignIn: boolean; unreachable: boolean; off: boolean }
type FoundState = "new" | "added" | "off" | "unsupported";
export interface FoundServer { name: string; address?: string | null; command: boolean; from: string; files: string; agents: string[]; state: FoundState }
export interface McpFailure { key: string; name: string; agent: string; project?: string | null; chat?: string | null; needsSignIn: boolean; origin: "server" | "project" | "agent"; removable: boolean }
interface ToolApproval { key: string; tool: string; project: string; agent: string }
export interface McpState {
  servers?: McpServerRow[] | null;
  own: McpServerRow[];
  checking: boolean;
  error?: string | null;
  gatewayOff?: string | null;
  found?: FoundServer[] | null;
  foundError?: string | null;
  failures: McpFailure[];
  approvals: ToolApproval[];
}
export interface McpVariable { name: string; value: string; secret: boolean; saved?: string | null }
export interface McpClient { id: string; secret: string; secretSaved: boolean; issuer: string; tokenEndpoint: string }
type McpDraftOrigin = "new" | "saved" | "agent";
export interface McpDraft { origin: McpDraftOrigin; source: string; name: string; command: boolean; program: string; args: string; url: string; variables: McpVariable[]; client?: McpClient | null; dropped: string[] }
export type McpField = "name" | "program" | "url" | "variable" | "clientId" | "issuer" | "tokenEndpoint";
export interface McpProblem { field: McpField; index: number; text: string }
export interface McpModule {
  now(server: string, project: string | null): McpState;
  onChange(server: string, project: string | null, listener: (state: McpState) => void): () => void;
  check(server: string, project: string | null): Promise<void>;
  draft(server: string, origin: McpDraftOrigin, source: string): McpDraft | null;
  problem(server: string, draft: McpDraft): McpProblem | null;
  save(server: string, draft: McpDraft): Promise<void>;
  turnOn(server: string, name: string, found: boolean): Promise<void>;
  remove(server: string, project: string | null, name: string, origin: "server" | "project" | "agent"): Promise<void>;
  signIn(server: string, project: string | null, name: string, chat: string | null): Promise<string | null>;
  finishSignIn(server: string, project: string | null, name: string, chat: string | null, address: string): Promise<void>;
  signOut(server: string, project: string | null, name: string): Promise<void>;
  revoke(server: string, approvals: string[]): Promise<void>;
}

export type TaskRunState = "never" | "queued" | "running" | "succeeded" | "failed";
interface TaskChat { thread: string; title: string }
export interface TaskRow {
  id: string; title: string; prompt: string; enabled: boolean; project: string; projectTitle: string;
  schedule: string; webhook: boolean; next?: number | null; run: TaskRunState; error?: string | null; chat?: TaskChat | null; madeIn?: TaskChat | null;
  address?: string | null; addressNote?: string | null;
}
export interface TaskList { tasks: TaskRow[]; zone?: string | null; error?: string | null }
export type ScheduleKind = "time" | "once" | "interval" | "webhook";
export type TaskThread = "new" | "continue" | "fresh";
export type TaskPlace = "worktree" | "root" | "checkout";
type FilterRule = "equals" | "notEquals" | "in" | "startsWith" | "exists";
export interface WebhookFilter { path: string; rule: FilterRule; value: string }
interface TaskModelOption { id: string; value: unknown }
interface TaskModel { instanceId: string; model: string; options?: TaskModelOption[] | null }
export interface TaskDraft {
  id?: string | null; title: string; prompt: string; enabled: boolean;
  kind: ScheduleKind; minutes: string; time: string; date: string; weekdays: number[];
  project: string; chat: string; thread: TaskThread; steer: boolean;
  place: TaskPlace; branch: string; fromOrigin: boolean; checkout: string;
  model?: TaskModel | null; gate: string;
  signed: boolean; signatureHeader: string; signaturePrefix: string; signatureEncoding: string; secret: string; secretSaved: boolean;
  repeatKey: string; joinKey: string; joinSeconds: string; filters: WebhookFilter[];
}
export type TaskField = "title" | "prompt" | "project" | "model" | "time" | "minutes" | "checkout" | "signature" | "repeatKey" | "joinKey" | "joinSeconds" | "filter";
interface TaskProblem { field: TaskField; index: number; text: string }
type DeliveryTone = "success" | "warning" | "error" | "outline";
export interface Delivery { id: string; label: string; tone: DeliveryTone; method: string; at: number; note?: string | null }
interface DeliveryDetail { label: string; tone: DeliveryTone; method: string; at: number; verified: boolean; error?: string | null; promptTitle: string; prompt: string; missing: string; headers: string; query: string; body: string; bodyCut: boolean }
export interface TasksModule {
  now(server: string): TaskList | null;
  onChange(server: string, listener: (list: TaskList | null) => void): () => void;
  draft(server: string, id: string | null, project: string | null): TaskDraft | null;
  problem(server: string, draft: TaskDraft): TaskProblem | null;
  save(server: string, draft: TaskDraft): Promise<void>;
  setEnabled(server: string, id: string, enabled: boolean): Promise<void>;
  run(server: string, id: string): Promise<void>;
  remove(server: string, id: string): Promise<void>;
  newAddress(server: string, id: string): Promise<void>;
  deliveries(server: string, id: string): Promise<Delivery[]>;
  delivery(server: string, id: string, delivery: string): Promise<DeliveryDetail>;
}

export interface ProcessRow { key: string; pid: number; depth: number; name: string; command: string; kind: string; cpu: number; memory: number; read: number; write: number; children: boolean; canStop: boolean }
export interface ProcessView { cpu: number; memory: number; read: number; write: number; serverPid: number; error?: string | null; rows: ProcessRow[] }
export interface UseBucket { at: number; cpu: number; peak: number; read: number; write: number }
interface UseRow { key: string; pid: number; name: string; command: string; kind: string; cpuSeconds: number; peakCpu: number; peakMemory: number; read: number; write: number }
export interface UseHistory { at: number; error?: string | null; buckets: UseBucket[]; rows: UseRow[] }
export interface ServerDiagnosticsModule {
  now(server: string): ProcessView | null;
  onChange(server: string, listener: (view: ProcessView | null) => void): () => void;
  stop(server: string, key: string, force: boolean): Promise<string | null>;
  history(server: string, minutes: number): Promise<UseHistory>;
  openLogs(server: string): Promise<void>;
}
interface ServerFacts { version: string; system: string; logs: string }
export interface ServerInfoModule {
  now(server: string): ServerFacts | null;
  onChange(server: string, listener: (facts: ServerFacts | null) => void): () => void;
  service(server: string): Promise<ServerService>;
  setService(server: string, enabled: boolean): Promise<ServerService>;
}
export interface ServerService { state: "unavailable" | "off" | "on" | "broken"; problem?: string | null }

type MarkKind = "lucide" | "emoji" | "monogram";
interface ChosenMark { kind: MarkKind; value: string; color?: string | null }
export interface ProjectInfo { title: string; path: string; mark?: ChosenMark | null; file?: string | null; picture?: string | null; pinned: boolean; archived: boolean; threads: number }
export interface ProjectCheckout { server: string; project: string; path: string; checkout: string; threads: number }
interface ProjectGroup { title: string; pinned: boolean; archived: boolean; checkouts: ProjectCheckout[] }
export interface ProjectFolder { path: string; shown: string; name: string; state: "git" | "plain" | "missing"; fixed: boolean; offered: boolean }
export interface LayoutCommand { kind: "create" | "remove"; title: string; about: string; command: string; approved: boolean }
export interface PictureFile { path: string; name: string }
interface FolderChoices { folders: { name: string; path: string }[]; up?: string | null; missing: boolean }
export interface ProjectDetailsModule {
  now(server: string, project: string): ProjectInfo | null;
  onChange(server: string, project: string, listener: (details: ProjectInfo | null) => void): () => void;
  group(server: string, project: string, all: SidebarGrouping, rules: SidebarGroupingRule[]): ProjectGroup | null;
  rename(server: string, project: string, title: string): Promise<void>;
  setMark(server: string, project: string, mark: ChosenMark | null): Promise<void>;
  setPicture(server: string, project: string, path: string): Promise<void>;
  markProblem(kind: MarkKind, value: string): string | null;
  pictures(server: string, project: string, query: string): Promise<PictureFile[]>;
  setPinned(server: string, project: string, pinned: boolean): Promise<void>;
  setArchived(server: string, project: string, archived: boolean): Promise<void>;
  remove(server: string, project: string): Promise<void>;
  folders(server: string, project: string): Promise<ProjectFolder[]>;
  addFolder(server: string, project: string, path: string): Promise<ProjectFolder[]>;
  removeFolder(server: string, project: string, path: string): Promise<ProjectFolder[]>;
  beside(server: string, project: string): string;
  browse(server: string, path: string): Promise<FolderChoices>;
  layout(server: string, project: string): Promise<LayoutCommand[]>;
  approve(server: string, project: string, kind: "create" | "remove", command: string, approved: boolean): Promise<LayoutCommand[]>;
}
export type ActionIcon = "play" | "test" | "lint" | "configure" | "build" | "debug";
export interface ActionDraft { name: string; command: string; icon: ActionIcon; keys: string; onWorktree: boolean; waits: boolean; onSettle: boolean; stopOnSettle: boolean; preview: string; openPreview: boolean }
export interface ActionRow extends ActionDraft { id: string }
export interface ActionList { rows: ActionRow[]; own: boolean; declared: ActionRow[]; fileProblem?: string | null }
export type ActionField = "name" | "command" | "preview";
export interface ProjectActionsModule {
  now(server: string, project: string | null): ActionList | null;
  onChange(server: string, project: string | null, listener: (list: ActionList | null) => void): () => void;
  problem(draft: ActionDraft): { field: ActionField; text: string } | null;
  save(server: string, project: string | null, id: string | null, draft: ActionDraft): Promise<void>;
  remove(server: string, project: string | null, id: string): Promise<void>;
  reset(server: string, project: string): Promise<void>;
}

export interface ArchivedRow { key: string; server: string; thread?: string | null; title: string; place?: string | null; mark?: ChosenMark | null; picture?: string | null; archivedAt: number; createdAt: number; last: boolean }
export interface ArchiveView { rows: ArchivedRow[]; total: number; loading: boolean; problems: string[] }
export interface ArchiveModule {
  onChange(scope: SettingsScope, query: string, listener: (view: ArchiveView) => void): () => void;
  retry(): void;
  unarchive(server: string, thread: string): Promise<void>;
  remove(server: string, thread: string): Promise<void>;
}

export interface LicenseRow { key: string; name: string; version: string; license: string; url: string; parts: string }
interface LicenseList { rows: LicenseRow[]; total: number }
export interface LicensesModule { find(query: string): LicenseList; text(key: string): string }
