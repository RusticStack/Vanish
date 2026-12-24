// Invented projects, chats and settings behind the client's interface, for tests, pictures and
// `VANISH_FIXTURES=1`.
import { signal, type Signal } from "nsh";
import type { Alert, LocalServerStatus } from "vanish-native";
import { chatKey, type ChatRef, type Client, type Connection, type KeyRule, type Project, type PullRequestState, type Row, type Thread } from "../shell/client";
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

const code = "```ts\nclamp(12, 0, 10); // 10\nclamp(-3, 0, 10); // 0\n```";

function showcase(): Row[] {
  return [
    { key: "u1", kind: "message", role: "user", text: "Add `clamp` next to `sum` and run the tests.", time: "11:58", streaming: false },
    { key: "f1", kind: "turnFold", label: "Worked for 8.5s" },
    {
      key: "a1",
      kind: "message",
      role: "assistant",
      time: "11:59",
      streaming: false,
      text: `### Done\n\nI added \`clamp\` next to \`sum\` and the tests pass.\n\n- Reads the manifest first\n- Asks before it writes\n- Streams a terminal result\n\n${code}\n\n| Step | Tool | Result |\n| --- | --- | --- |\n| Read | \`read\` | 1 file |\n| Edit | \`edit\` | +4 lines |\n| Test | \`execute\` | 12 passed |`,
    },
  ];
}

export interface FixtureOptions {
  keybindings?: KeyRule[];
  /** No projects and no threads: the first start against an empty server. */
  empty?: boolean;
  /** Why the server on this computer does not start. */
  serverError?: string;
}

const alertListeners = new Set<(alerts: readonly Alert[]) => void>();
/** A chat tells the user something, as if a server had sent it. */
export const raiseAlert = (alert: Alert) => alertListeners.forEach((listener) => listener([alert]));

export function fixtureClient(options: FixtureOptions = {}): Client {
  const threadList = fixtureList<Thread>(options.empty ? [] : threads, (thread) => chatKey({ server: thread.server, thread: thread.id }));
  const projectList = signal<readonly Project[]>(options.empty ? [] : projects);
  const connections = signal<readonly Connection[]>([
    { server: SERVER, label: "This computer", connected: true, text: "Connected" },
  ]);
  const rows = new Map<string, Signal<readonly Row[]>>();
  const chatRows = (chat: ChatRef) => {
    const key = chatKey(chat);
    let list = rows.get(key);
    if (!list) rows.set(key, (list = signal<readonly Row[]>(chat.thread === "queue" ? showcase() : [])));
    return list;
  };
  const change = async (chat: ChatRef, patch: Partial<Thread>) =>
    threadList.update((list) =>
      list.map((item) => (item.server === chat.server && item.id === chat.thread ? { ...item, ...patch } : item)),
    );
  let sent = 0;
  const localServer = signal<LocalServerStatus>(options.serverError ? { state: "failed", error: options.serverError } : { state: "running" });
  return {
    connections,
    projects: projectList,
    threads: threadList,
    waiting: () => threadList.all().filter((item) => item.attention || item.unread).length,
    rows: (chat) => chatRows(chat)(),
    keybindings: () => options.keybindings ?? null,
    localServer,
    working: () => threadList.all().filter((item) => item.server === SERVER && item.status === "running").length,
    onAlerts: (listener) => {
      alertListeners.add(listener);
      return () => void alertListeners.delete(listener);
    },
    retryLocalServer: () => localServer.set({ state: "running" }),
    stopLocalServer: async () => true,
    renameThread: (chat, title) => change(chat, { title }),
    setThreadPinned: (chat, pinned) => change(chat, { pinned }),
    setThreadSettled: (chat, settled) => change(chat, { settled }),
    markRead: (chat) => {
      if (threadList.find(chatKey(chat))?.unread) void change(chat, { unread: false });
    },
    deleteThread: async (chat) => threadList.update((list) => list.filter((item) => item.id !== chat.thread || item.server !== chat.server)),
    sendMessage: async (chat, text) => {
      sent += 1;
      chatRows(chat).update((list) => [...list, { key: `sent-${sent}`, kind: "message", role: "user", text, time: "12:00", streaming: false }]);
      await change(chat, { updatedAt: NOW });
    },
    startFromPullRequest: async (server, projectId, reference) => {
      const number = Number(/(\d+)\/?$/.exec(reference)![1]);
      const id = `pull-${number}`;
      const made = thread(id, projectId, `Pull request #${number}`, { server, updatedAt: NOW, pullRequest: pull(number, "open", "pending") });
      threadList.update((list) => [made, ...list.filter((item) => item.id !== id)]);
      return { server, thread: id };
    },
    cloneRepository: async (server, url) => {
      const title = url.replace(/\/+$/, "").replace(/\.git$/, "").split(/[\/:]/).pop()!;
      const made: Project = { server, id: `clone-${title}`, title, path: `C:/work/${title}` };
      projectList.update((list) => [...list.filter((item) => item.id !== made.id), made]);
      return made;
    },
  };
}
