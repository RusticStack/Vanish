// What the thread panel shows. Rust picks the limits that apply to the chat and works out
// their pace; this file only names it.
import type { ChatRef } from "../../shell/api";
import type { ProviderName } from "../../ui";

export interface Editor {
  id: string;
  label: string;
}

export interface Script {
  id: string;
  name: string;
  command: string;
  /** Runs by itself after a worktree was made. */
  onWorktree: boolean;
}

export type Tone = "error" | "warning" | null;

export interface Limit {
  id: string;
  /** Such as "5h" or "Weekly". */
  label: string;
  account: string | null;
  /** What the row and its bar show: used or left, as the user chose. */
  shown: number;
  left: number;
  tone: Tone;
  /** Where the bar would be on an even pace; null when that is not known. */
  tick: number | null;
  pace: "ahead" | "on" | "under" | null;
  timeLeft: number | null;
  resetsAt: number | null;
}

/** The limits of one provider's account, or of a pool of them. */
export interface LimitGroup {
  key: string;
  provider: ProviderName | null;
  label: string;
  account: string | null;
  accounts: number;
  weekly: boolean;
  /** What the folded line says. */
  summary: Limit[];
  more: number;
  limits: Limit[];
}

export interface Usage {
  showUsed: boolean;
  groups: LimitGroup[];
  /** Why there are none, when the provider said so. */
  unavailable: string | null;
}

export interface ContextWindow {
  used: number;
  max: number | null;
  percent: number | null;
  compactAt: number | null;
  input: number | null;
  cached: number | null;
  output: number | null;
}

export interface Panel {
  server: string;
  thisMachine: boolean;
  /** What is wrong with the connection, in words; null while it is up. */
  trouble: string | null;
  /** The folder the chat works in; null for a chat without one. */
  folder: string | null;
  editors: Editor[];
  /** Why no editor can be opened there, if so. */
  noEditors: string | null;
  scripts: Script[];
  usage: Usage | null;
  context: ContextWindow | null;
}

export interface PanelData {
  panel(chat: ChatRef): Panel | null;
  /** Each rejects with what the server said. */
  openIn(chat: ChatRef, editor: string): Promise<void>;
  runScript(chat: ChatRef, script: string): Promise<void>;
  saveScript(chat: ChatRef, script: { id: string | null; name: string; command: string; onWorktree: boolean }): Promise<void>;
  deleteScript(chat: ChatRef, script: string): Promise<void>;
}

let current: PanelData | null = null;

/** Set once at startup, before the panel renders. */
export function providePanelData(data: PanelData) {
  current = data;
}

export function panelData(): PanelData {
  if (!current) throw new Error("no thread panel data provided");
  return current;
}
