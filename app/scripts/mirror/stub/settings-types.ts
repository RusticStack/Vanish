// What ext/vanish-native/src/settings*.rs gives TSX. Keep it in step with the Rust side.
export interface SettingsScope { server?: string | null; project?: string | null }
export type ValueSource = "builtIn" | "server" | "projectFile" | "project";
export type SaveStage = "saved" | "saving" | "waiting" | "failed";
export interface ProjectAt { server: string; project: string }
export interface Setting { value: unknown; source: ValueSource; mixed: boolean; serverOnly: boolean; save: SaveStage; error?: string | null; projects: ProjectAt[] }
export interface Layer { source: ValueSource; value: unknown }
export interface SampleServer { server: string; settings: unknown; away: boolean; refuses?: string | null }
export interface ServerSettingsModule {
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

export interface ModelValue { id: string; label: string }
export interface ModelOption { id: string; label: string; toggle: boolean; choices: ModelValue[]; defaultValue?: string | null }
export interface ModelChoice { instanceId: string; provider: string; account: string; model: string; name: string; options: ModelOption[]; /** It can write titles and commit messages. */ writes: boolean; problem?: string | null }
export interface ModelChoicesModule {
  now(server: string): ModelChoice[];
  onChange(server: string, listener: (models: ModelChoice[]) => void): () => void;
}

export type SignedIn = "yes" | "no" | "unknown";
export interface GitHubState { installed: boolean; version?: string | null; signedIn: SignedIn; account?: string | null; host?: string | null; detail?: string | null; hint?: string | null }
export interface GitHubModule { check(server: string): Promise<GitHubState> }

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

export type CleanupKind = "worktree" | "browserArtifacts" | "logs";
export type CleanupOutcome = "removed" | "kept" | "failed";
export interface CleanupEntry { key: string; kind: CleanupKind; outcome: CleanupOutcome; name: string; reason: string; path?: string | null; thread?: string | null; bytes?: number | null; files?: number | null }
export interface CleanupRun { finishedAt: number; removed: number; kept: number; failed: number; bytesFreed: number; omitted: number; entries: CleanupEntry[] }
export interface CleanupState { last?: CleanupRun | null }
export interface CleanupModule {
  now(server: string): CleanupState | null;
  onChange(server: string, listener: (state: CleanupState | null) => void): () => void;
  run(server: string): Promise<void>;
}

export interface DatabaseSpace { reclaimable: number; canReclaim: boolean; command: string; minutes: number; failure?: string | null }
export interface DatabaseModule {
  now(server: string): DatabaseSpace | null;
  onChange(server: string, listener: (space: DatabaseSpace | null) => void): () => void;
  reclaim(server: string): Promise<void>;
}

// MCP servers, with the texts to show.
export type McpGroup = "signedIn" | "needsSignIn" | "other";
export type McpTone = "ready" | "muted" | "warning" | "error";
export interface McpNote { label: string; detail: string; tone: McpTone }
export interface McpServerRow { name: string; address: string; command: boolean; group: McpGroup; note?: McpNote | null; canSignIn: boolean; unreachable: boolean; off: boolean; eager?: boolean | null }
export type FoundState = "new" | "added" | "off" | "unsupported";
export interface FoundServer { name: string; address?: string | null; command: boolean; from: string; files: string; agents: string[]; state: FoundState; eager?: boolean | null }
export interface McpFailure { key: string; name: string; agent: string; project?: string | null; chat?: string | null; needsSignIn: boolean; origin: "server" | "project" | "agent"; removable: boolean }
export interface ToolApproval { key: string; tool: string; project: string; agent: string }
export interface McpState {
  /** Null while the server looks at them for the first time. */
  servers?: McpServerRow[] | null;
  /** The ones of the project asked for, and no other. */
  own: McpServerRow[];
  checking: boolean;
  error?: string | null;
  /** Why the sign-ins are not used, while the gateway is off. */
  gatewayOff?: string | null;
  found?: FoundServer[] | null;
  foundError?: string | null;
  failures: McpFailure[];
  approvals: ToolApproval[];
}
export interface McpVariable { name: string; value: string; secret: boolean; saved?: string | null }
export interface McpClient { id: string; secret: string; secretSaved: boolean; issuer: string; tokenEndpoint: string }
export type McpDraftOrigin = "new" | "saved" | "agent";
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
  setEager(server: string, name: string, eager: boolean): Promise<void>;
  remove(server: string, project: string | null, name: string, origin: "server" | "project" | "agent"): Promise<void>;
  signIn(server: string, project: string | null, name: string, chat: string | null): Promise<string | null>;
  finishSignIn(server: string, project: string | null, name: string, chat: string | null, address: string): Promise<void>;
  signOut(server: string, project: string | null, name: string): Promise<void>;
  revoke(server: string, approvals: string[]): Promise<void>;
}

// Prompts that run on a schedule or when another program calls.
export type TaskRunState = "never" | "queued" | "running" | "succeeded" | "failed";
export interface TaskChat { thread: string; title: string }
export interface TaskRow {
  id: string; title: string; prompt: string; enabled: boolean; project: string; projectTitle: string;
  /** "Weekdays at 09:30". */
  schedule: string; webhook: boolean; next?: number | null; run: TaskRunState; error?: string | null; chat?: TaskChat | null; madeIn?: TaskChat | null;
  /** The address other programs call, once the task is saved. */
  address?: string | null; addressNote?: string | null;
}
export interface TaskList { tasks: TaskRow[]; zone?: string | null; error?: string | null }
export type ScheduleKind = "time" | "once" | "interval" | "webhook";
export type TaskThread = "new" | "continue" | "fresh";
export type TaskPlace = "worktree" | "root" | "checkout";
export type FilterRule = "equals" | "notEquals" | "in" | "startsWith" | "exists";
export interface WebhookFilter { path: string; rule: FilterRule; value: string }
export interface TaskModelOption { id: string; value: unknown }
export interface TaskModel { instanceId: string; model: string; options?: TaskModelOption[] | null }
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
export interface TaskProblem { field: TaskField; index: number; text: string }
export type DeliveryTone = "success" | "warning" | "error" | "outline";
export interface Delivery { id: string; label: string; tone: DeliveryTone; method: string; at: number; note?: string | null }
export interface DeliveryDetail { label: string; tone: DeliveryTone; method: string; at: number; verified: boolean; error?: string | null; promptTitle: string; prompt: string; missing: string; headers: string; query: string; body: string; bodyCut: boolean }
export interface TasksModule {
  now(server: string): TaskList | null;
  onChange(server: string, listener: (list: TaskList | null) => void): () => void;
  /** The form for a saved task, or for a new one in the project. */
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

// Password managers that variables of accounts can be read from.
export interface SecretStore { id: string; label: string; account?: string | null; supported: boolean; /** What reads from it: "Claude · API_KEY". */ uses: string[] }
export interface SecretStoreProblem { name?: string | null; account?: string | null }
export interface SecretStoresModule {
  now(server: string): SecretStore[] | null;
  onChange(server: string, listener: (stores: SecretStore[] | null) => void): () => void;
  problem(server: string, id: string | null, name: string, account: string): SecretStoreProblem | null;
  save(server: string, id: string | null, name: string, account: string): Promise<void>;
  remove(server: string, id: string): Promise<void>;
}

// What a server's processes use, what it wrote into its logs, and where it sends them.
export interface ProcessRow { key: string; pid: number; depth: number; name: string; command: string; kind: string; cpu: number; memory: number; read: number; write: number; cpuSeconds: number; children: boolean; canStop: boolean }
export interface ProcessView { cpu: number; memory: number; read: number; write: number; serverPid: number; at: number; error?: string | null; rows: ProcessRow[] }
export interface UseBucket { at: number; cpu: number; peak: number; memory: number; read: number; write: number }
export interface UseRow { key: string; pid: number; name: string; command: string; kind: string; cpuSeconds: number; peakCpu: number; peakMemory: number; read: number; write: number }
export interface UseHistory { at: number; error?: string | null; buckets: UseBucket[]; rows: UseRow[] }
export interface FailedSpan { name: string; cause: string; ms: number; at: number }
export interface CommonFailure { name: string; cause: string; count: number; at: number }
export interface SlowSpan { name: string; ms: number; at: number; trace: string }
export interface LogLine { level: string; span: string; text: string; at: number; trace: string }
export interface SpanCount { name: string; count: number; failures: number; average: number; longest: number }
export interface LogReport { at: number; spans: number; failed: number; slow: number; slowFrom: number; unreadable: number; note?: string | null; failures: FailedSpan[]; common: CommonFailure[]; slowest: SlowSpan[]; lines: LogLine[]; names: SpanCount[] }
export type ExportSignal = "traces" | "metrics" | "logs";
export interface ExportAddress { signal: ExportSignal; saved: string; running: string; /** What fixes it instead of the setting. */ fixedBy?: string | null }
export interface ExportAddresses { traces: string; metrics: string; logs: string }
export interface ExportCheck { ok: boolean; text: string }
export interface ServerDiagnosticsModule {
  /** Measured only while somebody listens. */
  now(server: string): ProcessView | null;
  onChange(server: string, listener: (view: ProcessView | null) => void): () => void;
  /** Resolves to a text when the process had ended before. */
  stop(server: string, key: string, force: boolean): Promise<string | null>;
  history(server: string, minutes: number): Promise<UseHistory>;
  logs(server: string): Promise<LogReport>;
  openLogs(server: string): Promise<void>;
  exports(server: string): Promise<ExportAddress[]>;
  checkExport(server: string, signal: ExportSignal, address: string): Promise<ExportCheck>;
  saveExports(server: string, addresses: ExportAddresses): Promise<void>;
}

// A project's name and mark, the folders that belong to it, and its actions.
export type MarkKind = "lucide" | "emoji" | "monogram";
export interface ChosenMark { kind: MarkKind; value: string; color?: string | null }
export interface ProjectInfo { title: string; path: string; mark?: ChosenMark | null; /** A picture file in the project, when one was chosen. */ file?: string | null; /** The address of the picture that shows. */ picture?: string | null; pinned: boolean; archived: boolean; threads: number }
export interface ProjectFolder { path: string; /** Short, below the project's own folder. */ shown: string; name: string; state: "git" | "plain" | "missing"; /** Found inside the project: there as long as it is on the disk. */ fixed: boolean; /** Named in the project's workspace file, not added yet. */ offered: boolean }
export interface LayoutCommand { kind: "create" | "remove"; title: string; about: string; command: string; approved: boolean }
export interface PictureFile { path: string; name: string }
export interface FolderChoices { folders: { name: string; path: string }[]; up?: string | null; missing: boolean }
export interface ProjectDetailsModule {
  now(server: string, project: string): ProjectInfo | null;
  onChange(server: string, project: string, listener: (details: ProjectInfo | null) => void): () => void;
  rename(server: string, project: string, title: string): Promise<void>;
  /** Null: the picture the project brings along, or its letters. */
  setMark(server: string, project: string, mark: ChosenMark | null): Promise<void>;
  setPicture(server: string, project: string, path: string): Promise<void>;
  /** What is wrong with typed letters or a typed emoji. */
  markProblem(kind: MarkKind, value: string): string | null;
  pictures(server: string, project: string, query: string): Promise<PictureFile[]>;
  setPinned(server: string, project: string, pinned: boolean): Promise<void>;
  setArchived(server: string, project: string, archived: boolean): Promise<void>;
  remove(server: string, project: string): Promise<void>;
  folders(server: string, project: string): Promise<ProjectFolder[]>;
  addFolder(server: string, project: string, path: string): Promise<ProjectFolder[]>;
  removeFolder(server: string, project: string, path: string): Promise<ProjectFolder[]>;
  /** The folder that holds the project's own one, with a separator at its end. */
  beside(server: string, project: string): string;
  browse(server: string, path: string): Promise<FolderChoices>;
  layout(server: string, project: string): Promise<LayoutCommand[]>;
  /** Sends the text on screen, so that a command that changed since is not approved unseen. */
  approve(server: string, project: string, kind: "create" | "remove", command: string, approved: boolean): Promise<LayoutCommand[]>;
}
export type ActionIcon = "play" | "test" | "lint" | "configure" | "build" | "debug";
export interface ActionDraft { name: string; command: string; icon: ActionIcon; keys: string; onWorktree: boolean; waits: boolean; onSettle: boolean; stopOnSettle: boolean; preview: string; openPreview: boolean }
export interface ActionRow extends ActionDraft { id: string }
export interface ActionList { rows: ActionRow[]; /** The project has a list of its own instead of the default one. */ own: boolean; /** Declared in the project's file and not in the list. */ declared: ActionRow[]; fileProblem?: string | null }
export type ActionField = "name" | "command" | "preview" | "keys";
export interface ProjectActionsModule {
  now(server: string, project: string | null): ActionList | null;
  onChange(server: string, project: string | null, listener: (list: ActionList | null) => void): () => void;
  problem(draft: ActionDraft): { field: ActionField; text: string } | null;
  /** `id` null makes a new one. */
  save(server: string, project: string | null, id: string | null, draft: ActionDraft): Promise<void>;
  remove(server: string, project: string | null, id: string): Promise<void>;
  /** The project uses the default list again. */
  reset(server: string, project: string): Promise<void>;
}

// Archived threads, in the order the page shows them.
export interface ArchivedRow { key: string; server: string; /** Null: the heading of a project. */ thread?: string | null; title: string; /** The server, when there are several. */ place?: string | null; mark?: ChosenMark | null; picture?: string | null; archivedAt: number; createdAt: number; /** The last one of its project. */ last: boolean }
export interface ArchiveView { rows: ArchivedRow[]; /** How many there are without the search. */ total: number; loading: boolean; /** Servers whose list did not come, and why. */ problems: string[] }
export interface ArchiveModule {
  onChange(scope: SettingsScope, query: string, listener: (view: ArchiveView) => void): () => void;
  retry(): void;
  unarchive(server: string, thread: string): Promise<void>;
  remove(server: string, thread: string): Promise<void>;
}

// The notices of what Vanish is built from. They are part of the app.
export interface LicenseRow { key: string; name: string; version: string; license: string; url: string; /** "App", "Server" or both. */ parts: string }
export interface LicenseList { rows: LicenseRow[]; total: number }
export interface LicensesModule { find(query: string): LicenseList; text(key: string): string }
