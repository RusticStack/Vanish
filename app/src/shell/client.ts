// What the app reads from and asks of its servers. The fixtures implement it now; the
// vanish-client binding will. Rows mirror vanish-client and vanish-timeline in camelCase.

/** A thread on one server. */
export interface ChatRef {
  server: string;
  thread: string;
}

/** A map key for a chat. */
export const chatKey = (chat: ChatRef) => `${chat.server}/${chat.thread}`;
export const sameChat = (a: ChatRef | null | undefined, b: ChatRef | null | undefined) =>
  a?.server === b?.server && a?.thread === b?.thread;

export type Provider = "claude" | "codex" | "antigravity";
export type ThreadStatus = "idle" | "running" | "failed" | "done";

export interface Project {
  server: string;
  id: string;
  title: string;
  path: string;
  pinned: boolean;
}

export interface PullRequestState {
  number: number;
  state: "draft" | "open" | "merged" | "closed";
  /** Null when the repository has none, or they no longer matter. */
  checks: "passing" | "failing" | "pending" | null;
  url: string;
}

export interface Thread {
  server: string;
  id: string;
  /** Null for a chat that belongs to no project. */
  projectId: string | null;
  title: string;
  provider: Provider;
  status: ThreadStatus;
  branch: string | null;
  /** Epoch milliseconds. */
  updatedAt: number;
  pinned: boolean;
  settled: boolean;
  unread: boolean;
  /** What the thread waits for from the user. */
  attention: "approval" | "question" | null;
  /** The pull request linked to the thread. */
  pullRequest: PullRequestState | null;
}

export interface WorkEntry {
  id: string;
  label: string;
  failed: boolean;
}

export type Row = { key: string } & (
  | { kind: "message"; role: "user" | "assistant"; text: string; time: string; streaming: boolean }
  | { kind: "work"; entries: WorkEntry[] }
  | { kind: "turnFold"; label: string }
  | { kind: "working"; startedAt: number }
  | { kind: "proposedPlan"; text: string }
);

export interface Connection {
  server: string;
  label: string;
  connected: boolean;
  /** `ConnectionStatus.text()` of the client. */
  text: string;
}

/** One shortcut of the server's merged list: `keys` in NSH's syntax, `when` as written. */
export interface KeyRule {
  command: string;
  keys: string;
  when?: string;
}

export interface Client {
  /** Reactive reads: each returns the same value until something changed. */
  connections(): readonly Connection[];
  projects(): readonly Project[];
  threads(): readonly Thread[];
  rows(chat: ChatRef): readonly Row[];
  /** Null until a server sent its shortcuts: the app's own defaults apply. */
  keybindings(): readonly KeyRule[] | null;

  renameThread(chat: ChatRef, title: string): void;
  setThreadPinned(chat: ChatRef, pinned: boolean): void;
  setThreadSettled(chat: ChatRef, settled: boolean): void;
  markRead(chat: ChatRef): void;
  deleteThread(chat: ChatRef): void;
  sendMessage(chat: ChatRef, text: string): void;
  /** A thread in its own worktree for a pull request named by number or address. */
  startFromPullRequest(server: string, projectId: string, reference: string): Promise<ChatRef>;
  /** Clones the repository on the server and adds it as a project. */
  cloneRepository(server: string, url: string): Promise<Project>;
}

let current: Client | null = null;

/** Set once at startup, before anything renders. */
export function provideClient(client: Client) {
  current = client;
}

export function client(): Client {
  if (!current) throw new Error("no client provided");
  return current;
}

export const findThread = (chat: ChatRef) =>
  client().threads().find((thread) => thread.server === chat.server && thread.id === chat.thread);

export const findProject = (server: string, id: string | null) =>
  id === null ? undefined : client().projects().find((project) => project.server === server && project.id === id);
