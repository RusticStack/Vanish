// Stands in for ext/vanish-native/src/accounts.rs: only the shapes, because the pages show the
// invented accounts of features/settings/accounts/fixture.ts.
type Agent = "claude" | "codex" | "antigravity";
export interface AccountVariable { name: string; value: string; sensitive: boolean }
export interface AccountSetting { key: string; value: string }
export interface AccountModel { slug: string; name: string; isCustom: boolean; hidden: boolean; favorite: boolean; optionsFrom?: string | null; notes: string[] }
export interface LimitWindow { id: string; kind: "session" | "weekly" | "monthly" | "other"; label: string; usedPercent: number; resetsAt?: number | null }
export interface AccountLimits { checkedAt: number; windows: LimitWindow[]; needsUsageAccess: boolean; unavailable?: "unsupported" | "probeFailed" | null; message?: string | null }
export interface ProgramUpdate { latestVersion?: string | null; canUpdate: boolean; command?: string | null; required: boolean; phase: "idle" | "running" | "failed"; message?: string | null }
export interface Account {
  id: string; provider: Agent; name?: string | null; color?: string | null; enabled: boolean; offIn: string[]; defaultModel?: string | null; builtIn: boolean; changed: boolean;
  installed: boolean; canInstall: boolean; version?: string | null; status: "checking" | "ready" | "warning" | "error"; auth: "authenticated" | "unauthenticated" | "unknown";
  email?: string | null; plan?: string | null; message?: string | null; usageAccess: boolean; models: AccountModel[]; environment: AccountVariable[]; settings: AccountSetting[];
  limits?: AccountLimits | null; update?: ProgramUpdate | null;
}
export interface ServerAccounts { server: string; loaded: boolean; failure?: string | null; checkedAt?: number | null; accounts: Account[] }
export interface AccountEdit { name?: string | null; color?: string | null; enabled?: boolean | null; usageAccess?: boolean | null; environment?: AccountVariable[] | null; settings?: AccountSetting[] | null }
export interface AccountsModule {
  now(): ServerAccounts[]; onChange(listener: (accounts: ServerAccounts[]) => void): () => void;
  refresh(server: string): Promise<void>; add(server: string, provider: Agent, name: string, color: string | null): Promise<string>;
  change(server: string, id: string, edit: AccountEdit): Promise<void>; remove(server: string, id: string): Promise<void>; useInProject(server: string, id: string, project: string, used: boolean): Promise<void>; setDefault(server: string, id: string | null): Promise<void>;
  hideModels(server: string, id: string, slugs: string[], hidden: boolean): Promise<void>; setFavorite(server: string, id: string, slug: string, favorite: boolean): Promise<void>;
  moveModel(server: string, id: string, slug: string, down: boolean): Promise<void>; addModel(server: string, id: string, slug: string): Promise<void>;
  editModel(server: string, id: string, slug: string, name: string, optionsFrom: string | null): Promise<void>; removeModel(server: string, id: string, slug: string): Promise<void>;
  startSignIn(server: string, id: string, method: string | null): Promise<void>; finishSignIn(server: string, id: string, flow: string, pasted: string): Promise<void>;
  answerSignIn(server: string, id: string, flow: string, interaction: string, values: AccountSetting[]): Promise<void>; cancelSignIn(server: string, id: string, flow: string): Promise<void>; signOut(server: string, id: string): Promise<void>;
  install(server: string, id: string): Promise<void>; cancelInstall(server: string, id: string, operation: string): Promise<void>; update(server: string, id: string): Promise<void>;
}
export interface SignInInteraction { step: "browser" | "deviceCode" | "credentials"; id: string; url: string; accepts?: "code" | "url" | null; code: string; fields: { name: string; label: string; secret: boolean }[] }
export interface SignInState { phase: "idle" | "starting" | "waiting" | "verifying" | "succeeded" | "failed" | "cancelled"; flow?: string | null; message?: string | null; methods: { id: string; name: string; description?: string | null }[]; interaction?: SignInInteraction | null }
export interface InstallState { phase: "idle" | "downloading" | "extracting" | "verifying" | "failed"; operation?: string | null; downloadedBytes: number; totalBytes?: number | null; message?: string | null }

export const Accounts = new Proxy({}, { get: () => { throw new Error("Accounts is not in the stand-in"); } }) as AccountsModule;
declare class Followed<T> { constructor(server: string, id: string); now(): T; onChange(listener: (state: T) => void): () => void; dispose(): void }
const missing = class { constructor() { throw new Error("not in the stand-in"); } };
export const SignIn = missing as unknown as typeof Followed<SignInState>;
export const ProgramInstall = missing as unknown as typeof Followed<InstallState>;

// Stands in for ext/vanish-native/src/machines.rs in the same way.
export interface MachineDiagnosis { headline: string; hops: { label: string; result: "ok" | "failed" | "unchecked" }[]; steps: string[]; facts: { label: string; value: string }[] }
export interface Machine {
  id: string; kind: "local" | "tailscale" | "ssh" | "wsl"; label: string; os: string; address: string; enabled: boolean; pinned: boolean;
  phase: "off" | "connecting" | "connected" | "reconnecting" | "failed" | "offline"; activity?: string | null; attempt: number; retryAt?: number | null; diagnosis?: MachineDiagnosis | null;
  version?: string | null; updateAvailable: boolean; managed: boolean; hint?: string | null; weight: number; icon?: string | null; seenAs?: string | null;
}
export interface MachinePrompt { id: string; destination: string; prompt: string; masked: boolean; attempt: number }
export interface MachineList { machines: Machine[]; tailscale?: "on" | "off" | "missing" | null; tailscaleName?: string | null; loadBalancing: boolean; prompts: MachinePrompt[]; mcpUrl?: string | null; error?: string | null }
export interface SshHost { alias: string; hostname: string; username?: string | null; port?: number | null; knownHost: boolean }
export interface SshProbe { address: string; platform: string; installed?: string | null; running: boolean; sameAs?: string | null }
export interface SavedSsh { id: string; added: boolean }
export interface MachinesModule {
  now(): MachineList; onChange(listener: (list: MachineList) => void): () => void; refresh(): Promise<void>; hosts(): Promise<SshHost[]>;
  probe(host: string, username: string, port: string): Promise<SshProbe>; cancelProbe(): void; addSsh(host: string, username: string, port: string, label: string): Promise<string>;
  save(alias: string, hostname: string, username: string, port: string, label: string): Promise<SavedSsh>;
  setEnabled(id: string, enabled: boolean): Promise<void>; setPinned(id: string, pinned: boolean): Promise<void>; rename(id: string, label: string): Promise<void>; renameThis(name: string): Promise<void>; setIcon(id: string, icon: string | null): Promise<void>;
  setWeight(id: string, weight: number): Promise<void>; setLoadBalancing(enabled: boolean): Promise<void>; retry(id: string): Promise<void>; update(id: string): Promise<void>;
  stop(id: string): Promise<void>; end(id: string): Promise<void>; remove(id: string, uninstall: boolean): Promise<void>; answer(prompt: string, text: string): void; dismiss(prompt: string): void;
}
export const Machines = new Proxy({}, { get: () => { throw new Error("Machines is not in the stand-in"); } }) as MachinesModule;

// Stands in for ext/vanish-native/src/orca.rs in the same way.
export interface OrcaFinding {
  accounts: { key: string; provider: Agent; label: string; organization?: string | null; needsSignIn: boolean; inOrcaFolder: boolean; selected: boolean }[];
  servers: { key: string; label: string; configHost?: string | null; host: string; port: number; user?: string | null }[];
  projects: { key: string; name: string; path: string; git: boolean; hidden: boolean; fromChats: boolean; missing: boolean; worktrees: string[] }[];
  chats: { key: string; provider: Agent; title: string; project?: string | null; updatedAt: string; open: boolean; historyOnly?: number | null }[];
  reasons: string[]; leftOut: { what: string; reason: string }[]; warnings: string[]; present: string[]; removed: string[];
}
export interface OrcaPicks { items: { key: string; choice: "take" | "copy" | "skip" }[]; hiddenProjects: boolean; historyOnly: boolean; copyOpenChats: boolean }
export interface OrcaMoveState { done: number; total: number; finished: boolean; failure?: string | null }
export interface OrcaMoved { kind: "account" | "server" | "project" | "chat"; key: string; outcome: "added" | "refreshed" | "alreadyThere" | "skipped" | "failed"; detail?: string | null }
export const Orca = new Proxy({}, { get: () => { throw new Error("Orca is not in the stand-in"); } }) as { scan(): Promise<OrcaFinding | null>; scanPrograms(): Promise<OrcaFinding | null> };
export type OrcaSource = "orca" | "programs";
declare class Moving { constructor(from: OrcaSource, picks: OrcaPicks); now(): OrcaMoveState; onChange(listener: (state: OrcaMoveState) => void): () => void; items(): OrcaMoved[]; dispose(): void }
export const OrcaMove = missing as unknown as typeof Moving;
export type OrcaMove = Moving;
