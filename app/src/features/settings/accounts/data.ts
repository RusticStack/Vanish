// What the providers page and the first run know about the owner's accounts, and what they can ask
// for. Names follow packages/contracts (ServerProvider, ProviderAuthState, ProviderInstallState,
// ServerProviderUsageLimits). Times are epoch milliseconds.
import type { Provider } from "../../../shell/api";

export interface AccountModel {
  slug: string;
  name: string;
  isCustom: boolean;
  hidden: boolean;
  favorite: boolean;
  /** A custom model takes its choices from this one. */
  optionsFrom: string | null;
  /** What sets it apart, already in words: "Fast mode", "No reasoning". */
  notes: readonly string[];
}

export interface EnvironmentVariable {
  name: string;
  /** Empty for a saved sensitive value: the server never sends it back. */
  value: string;
  sensitive: boolean;
}

export interface UsageWindow {
  id: string;
  kind: "session" | "weekly" | "monthly" | "other";
  label: string;
  usedPercent: number;
  resetsAt: number | null;
}

/** The limits as far as the vendor's own program reports them. */
export interface UsageLimits {
  checkedAt: number;
  windows: readonly UsageWindow[];
  /** The owner has not allowed reading what the limits need. */
  needsUsageAccess: boolean;
  unavailable: { reason: "unsupported" | "probeFailed"; message: string | null } | null;
}

/** A newer version of the vendor's program, and how an update of it goes. */
export interface ProgramUpdate {
  latestVersion: string;
  /** Null when the program was installed in a way Vanish cannot update. */
  canUpdate: boolean;
  /** What to run by hand instead. */
  command: string | null;
  /** This version does not work with Vanish, so the update is not a choice. */
  required: boolean;
  phase: "idle" | "running" | "failed";
  message: string | null;
}

export type AuthStatus = "authenticated" | "unauthenticated" | "unknown";

/** One account: one folder of the vendor's program, with the program's own sign-in in it. */
export interface Account {
  id: string;
  provider: Provider;
  name: string;
  /** Hex, chosen by the owner. */
  color: string | null;
  enabled: boolean;
  /** New chats with this provider use it. */
  /** The model new chats start with, when they start with this account; null for the other accounts. */
  defaultModel: string | null;
  /** The provider's own first account: always there, so it is reset and not removed. */
  builtIn: boolean;
  /** Something differs from how it came, so a reset does something. */
  changed: boolean;
  installed: boolean;
  version: string | null;
  status: "checking" | "ready" | "warning" | "error";
  auth: { status: AuthStatus; email: string | null; label: string | null };
  /** What the last check found wrong, in words. */
  message: string | null;
  /** Vanish may read the program's own history for statistics. */
  usageAccess: boolean;
  models: readonly AccountModel[];
  environment: readonly EnvironmentVariable[];
  /** The saved settings of its program, by the names in fields.ts. Secrets come back as "saved". */
  config: Readonly<Record<string, string>>;
  limits: UsageLimits | null;
  update: ProgramUpdate | null;
}

export type AuthInteraction =
  | { type: "browser"; id: string; url: string; /** What the page hands back to paste here. */ accepts: "code" | "url" | null }
  | { type: "deviceCode"; id: string; url: string; userCode: string }
  | { type: "terminal"; id: string; output: string }
  | { type: "credentials"; id: string; fields: readonly { name: string; label: string; secret: boolean }[] };

export interface AuthMethod {
  id: string;
  name: string;
  description: string | null;
}

/** The vendor's own sign-in, as its program runs it. */
export interface AuthState {
  phase: "idle" | "starting" | "waiting" | "verifying" | "succeeded" | "failed" | "cancelled";
  message: string | null;
  interaction: AuthInteraction | null;
}

/** The vendor's program on one computer; every account of the provider uses it. */
export interface InstallState {
  phase: "missing" | "resolving" | "downloading" | "extracting" | "verifying" | "installed" | "failed";
  downloadedBytes: number;
  totalBytes: number | null;
  message: string | null;
  /** Vanish downloaded it, so Vanish can remove it. */
  canRemove: boolean;
  documentationUrl: string;
}

export interface ProviderPreferences {
  /** Keep the vendors' programs up to date by themselves. */
  autoUpdate: boolean;
  /** Minutes between checks; 0 turns them off. */
  checkMinutes: number;
  idleCompaction: "onReturn" | "beforeCacheExpires" | "off";
}

export interface AccountsState {
  phase: "loading" | "ready" | "failed";
  message: string | null;
  checkedAt: number | null;
  checking: boolean;
}

/** What the owner can change about an account; what is left out stays. */
export type AccountChange = Partial<Pick<Account, "name" | "color" | "enabled" | "usageAccess" | "environment" | "config">>;

export interface NewAccount {
  provider: Provider;
  name: string;
  color: string | null;
}

export type ModelChange =
  | { type: "hide"; slugs: readonly string[]; hidden: boolean }
  | { type: "favorite"; slug: string; favorite: boolean }
  /** One place up or down among the models of its group: favorites, shown, hidden. */
  | { type: "move"; slug: string; by: -1 | 1 }
  | { type: "add"; slug: string }
  /** `optionsFrom`: the model whose choices (reasoning, fast mode) the composer offers for it. */
  | { type: "edit"; slug: string; name: string; optionsFrom: string | null }
  | { type: "remove"; slug: string };

export interface AccountsData {
  /** Reactive reads: each returns the same value until something changed. */
  state(server: string): AccountsState;
  accounts(server: string): readonly Account[];
  preferences(server: string): ProviderPreferences;
  auth(server: string, id: string): AuthState;
  methods(server: string, id: string): readonly AuthMethod[];
  install(server: string, provider: Provider): InstallState;

  /** Commands reject with an Error whose message can be shown as it is. */
  refresh(server: string): Promise<void>;
  /** Makes the account's folder and returns its id. It is not signed in yet. */
  add(server: string, account: NewAccount): Promise<string>;
  change(server: string, id: string, change: AccountChange): Promise<void>;
  changeModels(server: string, id: string, change: ModelChange): Promise<void>;
  /** One account for all new chats of the server, whatever its provider; null lets Vanish choose.
   *  A model comes with it: the one in use when the provider stays the same, else the account's first favorite or shown one. */
  setDefault(server: string, id: string | null): Promise<void>;
  reset(server: string, id: string): Promise<void>;
  remove(server: string, id: string): Promise<void>;
  changePreferences(server: string, change: Partial<ProviderPreferences>): Promise<void>;

  startSignIn(server: string, id: string, method: string | null): Promise<void>;
  /** The pasted code or address, or the credential fields by name. */
  answerSignIn(server: string, id: string, interaction: string, values: Readonly<Record<string, string>>): Promise<void>;
  cancelSignIn(server: string, id: string): Promise<void>;
  signOut(server: string, id: string): Promise<void>;

  startInstall(server: string, provider: Provider): Promise<void>;
  cancelInstall(server: string, provider: Provider): Promise<void>;
  removeProgram(server: string, provider: Provider): Promise<void>;
  updateProgram(server: string, provider: Provider): Promise<void>;
}
