// Moving over from Orca. Shapes follow vanish-orca (`wire.rs`, `apply.rs`): what a scan found, what
// the owner chose, and what became of each item. No path of a login file and no secret is in here.
import type { Provider } from "../../../shell/api";

export interface OrcaAccount {
  key: string;
  provider: Provider;
  /** The address Orca shows, or "Default". */
  label: string;
  organization?: string;
  /** Its sign-in is in Orca's own vault, which nobody else opens. */
  needsSignIn: boolean;
  /** Its folder is in Orca's data: with that folder the account is gone too. */
  inOrcaFolder: boolean;
  selected: boolean;
}

export interface OrcaServer {
  key: string;
  label: string;
  configHost?: string;
  host: string;
  port: number;
  user?: string;
}

export interface OrcaProject {
  key: string;
  name: string;
  path: string;
  git: boolean;
  hidden: boolean;
  /** Not a project in Orca: a folder chats were held in. */
  fromChats: boolean;
  missing: boolean;
  worktrees: readonly string[];
}

export interface OrcaChat {
  key: string;
  provider: Provider;
  title: string;
  project?: string;
  updatedAt: string;
  /** Another program has it open right now. */
  open?: boolean;
  /** Can be shown and not continued: an index into `reasons`. */
  historyOnly?: number;
}

export interface OrcaScan {
  accounts: readonly OrcaAccount[];
  servers: readonly OrcaServer[];
  projects: readonly OrcaProject[];
  chats: readonly OrcaChat[];
  reasons: readonly string[];
  leftOut: readonly { what: string; reason: string }[];
  warnings: readonly string[];
  /** Keys of what is in Vanish already. */
  present?: readonly string[];
  /** Keys of what was moved earlier and removed in Vanish since: it comes back only when asked for. */
  removed?: readonly string[];
}

export interface OrcaChoices {
  items: Readonly<Record<string, "take" | "copy" | "skip">>;
  hiddenProjects: boolean;
  historyOnly: boolean;
  copyOpenChats: boolean;
}

export type OrcaOutcome = { type: "added" | "refreshed" | "alreadyThere" } | { type: "skipped" | "failed"; detail: string };

export interface OrcaReport {
  items: readonly { kind: "account" | "server" | "project" | "chat"; key: string; outcome: OrcaOutcome }[];
}

export interface OrcaData {
  /** "absent": Orca is not on this computer. */
  phase(): "unknown" | "looking" | "absent" | "found" | "failed";
  message(): string | null;
  scan(): OrcaScan | null;
  /** While items are moved. */
  progress(): { done: number; total: number } | null;
  report(): OrcaReport | null;

  /** Reads what Orca has. Forgets the last report. */
  look(): Promise<void>;
  /** Moves what was chosen. What is in Vanish already is not added twice; its chats are brought up to date. */
  move(choices: OrcaChoices): Promise<void>;
  /** Stops after the item at hand. What was moved stays, and the next time goes on from there. */
  stop(): void;
}
