// Invented projects, chats and settings behind the client's interface, for tests, pictures and
// `VANISH_FIXTURES=1`.
import { signal, Storage, type Signal } from "nsh";
import type { Alert, LocalServerStatus, QuitEffects } from "vanish-native";
import { chatKey, type ChatRef, type Client, type Connection, type Project, type PullRequestState, type Thread } from "../shell/client";
import { fixtureList } from "./list";

const SERVER = "local";
const NOW = Date.UTC(2026, 11, 23, 12, 0, 0);
const hours = (n: number) => NOW - n * 3_600_000;

const projects: Project[] = [
  { server: SERVER, id: "harbor", title: "harbor-api", path: "C:/work/harbor-api" },
  { server: SERVER, id: "lantern", title: "paper-lantern", path: "C:/work/paper-lantern" },
  { server: SERVER, id: "orchard", title: "orchard", path: "C:/work/orchard" },
];

const thread = (id: string, projectId: string | null, title: string, rest: Partial<Thread> = {}): Thread => ({
  server: SERVER,
  id,
  projectId,
  title,
  provider: "claude",
  status: "done",
  branch: "main",
  updatedAt: hours(3),
  pinned: false,
  settled: false,
  unread: false,
  attention: null,
  pullRequest: null,
  movedTo: null,
  ...rest,
});

const pull = (number: number, state: PullRequestState["state"], checks: PullRequestState["checks"] = null): PullRequestState => ({
  number,
  state,
  checks,
  url: `https://github.com/example/harbor-api/pull/${number}`,
});

const threads: Thread[] = [
  thread("queue", "harbor", "Refactor the event queue", { updatedAt: hours(0.02), branch: "refactor/queue", pinned: true, pullRequest: pull(42, "open", "passing") }),
  thread("flaky", "harbor", "Fix the flaky upload test", { status: "running", updatedAt: hours(0.2), provider: "codex", pullRequest: pull(41, "draft", "failing") }),
  thread("limits", "harbor", "Add rate limits to the public routes", { attention: "approval", status: "running", updatedAt: hours(1) }),
  thread("theme", "lantern", "Why does the sidebar flicker on resize?", { attention: "question", updatedAt: hours(5), unread: true }),
  thread("docs", "lantern", "Write the setup guide", { updatedAt: hours(26), provider: "antigravity", pullRequest: pull(38, "merged") }),
  thread("seed", "orchard", "Seed the database with sample orchards", { status: "failed", updatedAt: hours(30) }),
  thread("notes", null, "Ideas for the release notes", { branch: null, updatedAt: hours(50), settled: true }),
];

interface FixtureOptions {
  /** Other servers beside the one of this computer. */
  servers?: Connection[];
  /** Why the server on this computer does not start. */
  serverError?: string;
  /** What would end with the servers that quitting can end. */
  quitEffects?: readonly QuitEffects[];
  /** Another server gets the app's version. */
  updateServer?: () => Promise<void>;
}

const alertListeners = new Set<(alerts: readonly Alert[]) => void>();
/** A chat tells the user something, as if a server had sent it. */
export const raiseAlert = (alert: Alert) => alertListeners.forEach((listener) => listener([alert]));

/** What the fixtures of the areas do to its chats, besides what a server is asked for. */
export interface FixtureClient extends Client {
  change(chat: ChatRef, patch: Partial<Thread>): Promise<void>;
  /** A message went to the chat. */
  sentTo(chat: ChatRef): Promise<void>;
  /** The phone's offline example never hands these to a server. */
  sampleMessages(chat: ChatRef): readonly string[];
  sendSample(chat: ChatRef | null, project: string | null, text: string): ChatRef;
}

export function fixtureClient(options: FixtureOptions = {}): FixtureClient {
  const messages = new Map<string, Signal<readonly string[]>>();
  function messagesOf(chat: ChatRef) {
    const key = chatKey(chat);
    let rows = messages.get(key);
    if (!rows) messages.set(key, (rows = signal<readonly string[]>([])));
    return rows;
  }
  const threadList = fixtureList<Thread>(threads, (thread) => chatKey({ server: thread.server, thread: thread.id }));
  const connections = signal<readonly Connection[]>([
    { server: SERVER, label: "This computer", connected: true, text: "Connected", canUpdate: false },
    ...(options.servers ?? []),
  ]);
  const change = async (chat: ChatRef, patch: Partial<Thread>) =>
    threadList.update((list) =>
      list.map((item) => (item.server === chat.server && item.id === chat.thread ? { ...item, ...patch } : item)),
    );
  const localServer = signal<LocalServerStatus>(options.serverError ? { state: "failed", error: options.serverError } : { state: "running" });
  return {
    connections,
    projects: () => projects,
    threads: threadList,
    waiting: () => threadList.all().filter((item) => item.attention || item.unread).length,
    keybindings: () => null,
    localServer,
    working: () => threadList.all().filter((item) => item.server === SERVER && item.status === "running").length,
    onAlerts: (listener) => {
      alertListeners.add(listener);
      return () => void alertListeners.delete(listener);
    },
    retryLocalServer: () => localServer.set({ state: "running" }),
    updateServer: async (server) => {
      await options.updateServer?.();
      connections.update((list) => list.map((one) => (one.server === server ? { ...one, otherVersion: null, canUpdate: false } : one)));
    },
    endServer: async (server) => Storage.setItem(`fixture.ended.${server}`, "yes"),
    quitEffects: async () => options.quitEffects ?? [],
    renameThread: (chat, title) => change(chat, { title }),
    change,
    sampleMessages: (chat) => messagesOf(chat)(),
    sendSample(chat, project, text) {
      const destination = chat ?? { server: SERVER, thread: crypto.randomUUID() };
      messagesOf(destination).update((sent) => [...sent, text]);
      if (chat) void change(chat, { updatedAt: NOW });
      else threadList.update((list) => [thread(destination.thread, project, text.trim().split("\n")[0]?.slice(0, 60) || "Sample chat", { updatedAt: NOW }), ...list]);
      return destination;
    },
    sentTo: (chat) => change(chat, { updatedAt: NOW }),
    markRead: (chat) => {
      if (threadList.find(chatKey(chat))?.unread) void change(chat, { unread: false });
    },
    deleteThread: async (chat) => {
      messages.delete(chatKey(chat));
      threadList.update((list) => list.filter((item) => item.id !== chat.thread || item.server !== chat.server));
    },
  };
}
