// What the app reads from and asks of its servers: `nativeClient` over the Rust client, or
// `fixtureClient` with invented data for tests and pictures. The types come from Rust.
import type { Alert, Connection, LocalServerStatus, Project, Thread } from "vanish-native";
import type { LiveList } from "./live";

export type { Attention, Connection, Project, Provider, PullRequestState, Thread, ThreadStatus } from "vanish-native";

/** A thread on one server. */
export interface ChatRef {
  server: string;
  thread: string;
}

/** A map key for a chat. */
export const chatKey = (chat: ChatRef) => `${chat.server}/${chat.thread}`;
export const sameChat = (a: ChatRef | null | undefined, b: ChatRef | null | undefined) =>
  a?.server === b?.server && a?.thread === b?.thread;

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

/** One shortcut of the server's merged list: `keys` in NSH's syntax, `when` as written. */
export interface KeyRule {
  command: string;
  keys: string;
  when?: string;
}

/** Reads are signals. A command shows its effect at once, takes it back when it fails, and
 *  then rejects with the text to show: `attempt()` of `live.ts` shows it. */
export interface Client {
  connections(): readonly Connection[];
  projects(): readonly Project[];
  /** By `chatKey`: every thread that is not archived and not a subagent's. */
  threads: LiveList<Thread>;
  /** How many threads wait for the user or have something unread. */
  waiting(): number;
  rows(chat: ChatRef): readonly Row[];
  /** Null until a server sent its shortcuts: the app's own defaults apply. */
  keybindings(): readonly KeyRule[] | null;
  /** The server on this computer, which the app starts itself. */
  localServer(): LocalServerStatus;
  /** How many threads on this computer have an agent at work. */
  working(): number;
  /** What chats tell the user from now on. Servers send nothing while nobody listens. */
  onAlerts(listener: (alerts: readonly Alert[]) => void): () => void;

  renameThread(chat: ChatRef, title: string): Promise<void>;
  setThreadPinned(chat: ChatRef, pinned: boolean): Promise<void>;
  setThreadSettled(chat: ChatRef, settled: boolean): Promise<void>;
  markRead(chat: ChatRef): void;
  deleteThread(chat: ChatRef): Promise<void>;
  sendMessage(chat: ChatRef, text: string): Promise<void>;
  /** A thread in its own worktree for a pull request named by number or address. */
  startFromPullRequest(server: string, projectId: string, reference: string): Promise<ChatRef>;
  /** Clones the repository on the server and adds it as a project. */
  cloneRepository(server: string, url: string): Promise<Project>;
  retryLocalServer(): void;
  /** Ends the server on this computer and what its agents do. */
  stopLocalServer(): Promise<boolean>;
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

export const findThread = (chat: ChatRef) => client().threads.find(chatKey(chat));

export const findProject = (server: string, id: string | null | undefined) =>
  id == null ? undefined : client().projects().find((project) => project.server === server && project.id === id);
