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
export interface ModelChoice { instanceId: string; provider: string; account: string; model: string; name: string; options: ModelOption[]; problem?: string | null }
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
