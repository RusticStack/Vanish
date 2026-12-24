// What the providers page and the first run know about the owner's accounts, and what they can ask
// for. Names follow packages/contracts (ServerProvider, ProviderAuthState, ProviderInstallState,
// ServerProviderUsageLimits). Times are epoch milliseconds.
import type { Accessor } from "nsh";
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
  /** Null when only the program knows. */
  latestVersion: string | null;
  /** False when the program was installed in a way Vanish cannot update. */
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
  /** The projects that do without it. */
  offIn: readonly string[];
  /** The model new chats start with, when they start with this account; null for the other accounts. */
  defaultModel: string | null;
  /** The provider's own first account: always there, so it is reset and not removed. */
  builtIn: boolean;
  /** Something differs from how it came, so a reset does something. */
  changed: boolean;
  installed: boolean;
  /** Vanish can run the vendor's installer; not for a program at a path of the owner's own. */
  canInstall: boolean;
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
  | { type: "credentials"; id: string; fields: readonly { name: string; label: string; secret: boolean }[] };

export interface AuthMethod {
  id: string;
  name: string;
  description: string | null;
}

/** The vendor's own sign-in, as its program runs it. */
export interface AuthState {
  phase: "idle" | "starting" | "waiting" | "verifying" | "succeeded" | "failed" | "cancelled";
  /** Names the running sign-in in the commands. */
  flow: string | null;
  message: string | null;
  /** The ways to sign in; without a choice the program takes the first. */
  methods: readonly AuthMethod[];
  interaction: AuthInteraction | null;
}

/** The vendor's installer at work. Whether the program is there is the account's `installed`. */
export interface InstallState {
  phase: "idle" | "downloading" | "extracting" | "verifying" | "failed";
  /** Names the running installation in the commands. */
  operation: string | null;
  downloadedBytes: number;
  totalBytes: number | null;
  message: string | null;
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
  /** Follows the sign-in of an account until the component that asks is gone. */
  signIn(server: string, id: string): Accessor<AuthState>;
  /** Follows the installation of an account's program in the same way. */
  install(server: string, id: string): Accessor<InstallState>;

  /** Commands reject with an Error whose message can be shown as it is. */
  refresh(server: string): Promise<void>;
  /** Makes the account's folder and returns its id. It is not signed in yet. */
  add(server: string, account: NewAccount): Promise<string>;
  change(server: string, id: string, change: AccountChange): Promise<void>;
  changeModels(server: string, id: string, change: ModelChange): Promise<void>;
  /** Lets a project use the account like all others, or do without it. */
  useInProject(server: string, id: string, project: string, used: boolean): Promise<void>;
  /** One account for all new chats of the server, whatever its provider; null lets Vanish choose.
   *  A model comes with it: the one in use when the provider stays the same, else the account's first favorite or shown one. */
  setDefault(server: string, id: string | null): Promise<void>;
  reset(server: string, id: string): Promise<void>;
  remove(server: string, id: string): Promise<void>;

  startSignIn(server: string, id: string, method: string | null): Promise<void>;
  /** What the page gave the owner to paste: a code or an address. */
  finishSignIn(server: string, id: string, flow: string, pasted: string): Promise<void>;
  /** The fields the program asks for, by name. */
  answerSignIn(server: string, id: string, flow: string, interaction: string, values: Readonly<Record<string, string>>): Promise<void>;
  cancelSignIn(server: string, id: string, flow: string): Promise<void>;
  signOut(server: string, id: string): Promise<void>;

  /** For the program of an account; every account of its provider uses it. */
  startInstall(server: string, id: string): Promise<void>;
  cancelInstall(server: string, id: string, operation: string): Promise<void>;
  updateProgram(server: string, id: string): Promise<void>;
}
