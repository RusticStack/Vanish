// A list with every state at once, for pictures and tests. The app never loads it.
import { computed, signal } from "nsh";
import type { AgentNews } from "vanish-native";
import type { ChatRef } from "../../shell/api";
import { providerLabels } from "../../ui";
import type { Details, MenuState, Options, ProjectEntry, Row, SidebarData, ThreadRow } from "./data";
import { fixtureSidebar } from "./fixture";
import { activity, dropWorkspace, filtered, levels, type InventedProject, type InventedWorkspace } from "./fixture-levels";
import type { Machines, MachineWarning } from "./machines";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const ago = (time: number) => Date.now() - time;

const ORCHARD = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAxNiAxNiI+PHJlY3Qgd2lkdGg9IjE2IiBoZWlnaHQ9IjE2IiBmaWxsPSIjMTQ1MzJkIi8+PGNpcmNsZSBjeD0iOCIgY3k9IjkiIHI9IjUiIGZpbGw9IiNmOTczMTYiLz48cGF0aCBkPSJNOCA1QzggMyA5IDIgMTEgMkMxMSA0IDEwIDUgOCA1IiBmaWxsPSIjODZlZmFjIi8+PC9zdmc+";

const projects: ProjectEntry[] = [
  { key: "harbor", title: "harbor-api", pinned: true, icon: null, pictureOpen: false, members: [{ server: "local", id: "harbor", path: "C:/work/harbor-api" }, { server: "studio", id: "harbor", path: "/home/dev/harbor-api" }] },
  { key: "lantern", title: "paper-lantern", pinned: false, icon: null, pictureOpen: false, members: [{ server: "local", id: "lantern", path: "C:/work/paper-lantern" }] },
  { key: "orchard", title: "orchard", pinned: false, icon: null, picture: ORCHARD, pictureOpen: false, members: [{ server: "studio", id: "orchard", path: "/home/dev/orchard" }] },
  { key: "tides", title: "tide-tables", pinned: false, icon: null, pictureOpen: false, members: [{ server: "local", id: "tides", path: "C:/work/tide-tables" }] },
];

const pull = (number: number, state: "draft" | "open" | "merged" | "closed", checks: "passing" | "failing" | "pending" | null = null) => ({
  number, state, checks, url: `https://github.com/example/harbor-api/pull/${number}`,
});

function thread(id: string, title: string, rest: Partial<ThreadRow> = {}): Row {
  const project = projects.find((item) => item.key === (rest.project === undefined ? "harbor" : rest.project));
  const studio = rest.server === "studio";
  return {
    kind: "thread",
    depth: 0,
    thread: {
      server: "local", thread: id, look: "card", section: "active", title, retitling: false,
      project: project?.key ?? null, projectTitle: project?.title ?? null,
      serverLabel: studio ? "Studio" : "This computer", thisMachine: !studio,
      inWorktree: false, providers: ["claude"], status: "none", statusSince: null, recedes: true,
      time: ago(3 * HOUR), wakesAt: null, waitsForPullRequest: false, note: null, pinned: false, pullRequest: null, pullRequests: 0, subagents: 0, open: false, canSnooze: true,
      group: null, lastInGroup: false, started: false, finished: !rest.status || rest.status === "none", ...rest,
    },
  };
}

const members: ChatRef[] = [{ server: "local", thread: "g1" }, { server: "local", thread: "g2" }];

const cards: [string, Row][] = [
  ["draft:1", { kind: "draft", depth: 0, draft: { draft: "new/local/harbor", server: "local", projectId: "harbor", project: "harbor", preview: "Look at why the nightly backup is twice as large since Tuesday", open: false } }],
  ["divider", { kind: "divider", depth: 0 }],
  ["local:pin", thread("pin", "Refactor the event queue", { section: "pinned", pinned: true, inWorktree: true, pullRequest: pull(42, "open", "passing"), pullRequests: 3 })],
  ["local:run", thread("run", "Fix the flaky upload test", { status: "working", statusSince: ago(4 * MINUTE), providers: ["codex", "claude"], subagents: 2, pullRequest: pull(41, "draft", "failing"), pullRequests: 1 })],
  ["local:ask", thread("ask", "Add rate limits to the public routes", { status: "approval", note: "npm test -- routes/public --coverage", recedes: false })],
  ["studio:why", thread("why", "Why does the sidebar flicker on resize?", { server: "studio", project: "orchard", status: "input", note: "Does it also flicker with animations off?", recedes: false })],
  ["local:done", thread("done", "Write the setup guide", { project: "lantern", status: "done", recedes: false, providers: ["antigravity"], pullRequest: pull(38, "merged"), pullRequests: 1 })],
  ["group:active:g", { kind: "group", depth: 0, group: { group: "g", collapseKey: "active:g", section: "active", name: "Release 2.0", icon: { kind: "emoji", value: "\u{1F680}", color: null }, members, partial: false, collapsed: false, active: false, status: "none", wakesAt: null } }],
  ["local:g1", thread("g1", "Collect the breaking changes", { look: "member", group: "g", status: "failed", recedes: false })],
  ["local:g2", thread("g2", "Draft the announcement", { look: "member", group: "g", lastInGroup: true, retitling: true })],
  ["studio:limit", thread("limit", "Seed the database with sample orchards", { server: "studio", project: "orchard", status: "limited", recedes: false })],
  ["studio:off", thread("off", "Measure the cold start on the small machine", { server: "studio", project: "orchard", status: "reconnecting" })],
  ["local:woke", thread("woke", "Check the certificate before it expires", { project: null, status: "woke", recedes: false })],
  ["local:news", thread("news", "Compress the uploads", { status: "woke", recedes: false, note: "changes requested, checks failed", pullRequest: pull(37, "open", "failing"), pullRequests: 1 })],
  ["shelf:snoozed", { kind: "shelf", depth: 0, shelf: { section: "snoozed", count: 2, open: true, first: true } }],
  ["local:review", thread("review", "Move the logs to the new disk", { look: "slim", section: "snoozed", waitsForPullRequest: true, pullRequest: pull(36, "open", "pending"), pullRequests: 1 })],
  ["local:sleep", thread("sleep", "Ask the vendor about the new tariff", { look: "slim", section: "snoozed", project: "lantern", wakesAt: Date.now() + 20 * HOUR })],
  ["shelf:settled", { kind: "shelf", depth: 0, shelf: { section: "settled", count: 34, open: true, first: false } }],
  ["local:old", thread("old", "Ideas for the release notes", { look: "slim", section: "settled", project: null, time: ago(50 * HOUR) })],
  ["more", { kind: "more", depth: 0, more: { place: null, count: 25, total: 25, less: false, hidden: activity([]), worktrees: false } }],
];

const line = (id: string, title: string, rest: Partial<ThreadRow> = {}): ThreadRow => thread(id, title, { look: "folder", ...rest }).thread!;

/** The same as projects with their workspaces: every way in which these can stand below each other. */
const inside: InventedProject[] = [
  { key: "harbor", title: "harbor-api", pinned: true, workspaces: [
    { server: "local", projectId: "harbor", path: "C:/work/harbor-api", branch: "main", threads: [
      line("ask", "Add rate limits to the public routes", { status: "approval", recedes: false }),
      line("old1", "Tidy up the configuration of the test server", { providers: ["codex"] }),
    ] },
    { server: "local", projectId: "harbor", path: "C:/work/worktrees/harbor-api/refactor-queue", name: "refactor/queue", branch: "refactor/queue", threads: [
      line("pin", "Refactor the event queue", { section: "pinned", pinned: true, inWorktree: true, pullRequest: pull(42, "open", "passing"), pullRequests: 3 }),
    ], children: [
      { server: "local", projectId: "harbor", path: "C:/work/worktrees/retry", name: "port-the-retry-logic", branch: "vanish/port-the-retry-logic", threads: [
        line("child", "Port the retry logic and its tests", { inWorktree: true, status: "working", statusSince: ago(8 * MINUTE), providers: ["codex"] }),
      ] },
    ] },
    { server: "local", projectId: "harbor", path: "C:/work/worktrees/upload", name: "fix-flaky-upload", branch: "vanish/fix-flaky-upload", threads: [
      line("run", "Fix the flaky upload test", { status: "working", statusSince: ago(4 * MINUTE), inWorktree: true, providers: ["codex", "claude"], pullRequest: pull(41, "draft", "failing"), pullRequests: 1 }),
      line("lead1", "Compare the throughput of both queues", { inWorktree: true, started: true, status: "done", recedes: false }),
      line("lead2", "Write the migration notes", { inWorktree: true, started: true, providers: ["antigravity"] }),
      line("lead3", "Which routes still use the old session cookie?", { inWorktree: true, time: ago(28 * HOUR) }),
    ] },
    { server: "local", projectId: "harbor", path: "C:/work/worktrees/release-notes", name: "release-notes", branch: "vanish/release-notes", threads: [
      line("notes", "Draft the notes of release 2.0", { inWorktree: true, time: ago(30 * HOUR) }),
    ] },
  ] },
  { key: "lantern", title: "paper-lantern", pinned: false, workspaces: [
    { server: "local", projectId: "lantern", path: "C:/work/paper-lantern", branch: "main", threads: [
      line("done", "Write the setup guide", { project: "lantern", status: "done", recedes: false, providers: ["antigravity"], pullRequest: pull(38, "merged"), pullRequests: 1 }),
    ] },
  ] },
  { key: "orchard", title: "orchard", pinned: false, workspaces: [
    { server: "studio", projectId: "orchard", path: "/home/dev/orchard", branch: "main", threads: [
      line("why", "Why does the sidebar flicker on resize?", { server: "studio", project: "orchard", status: "input", recedes: false }),
      line("limit", "Seed the database with sample orchards", { server: "studio", project: "orchard", status: "limited", recedes: false }),
    ] },
  ] },
  { key: "tides", title: "tide-tables", pinned: false, workspaces: [{ server: "local", projectId: "tides", path: "C:/work/tide-tables", threads: [] }] },
  { key: "no-project", title: "No project", pinned: false, workspaces: null, threads: [line("woke", "Check the certificate before it expires", { project: null, status: "woke", recedes: false })] },
];

/** The list of projects, folded and ordered as the options say. */
const shelves = cards.slice(cards.findIndex(([key]) => key === "shelf:snoozed"));
const threads = (workspace: InventedWorkspace): ThreadRow[] => [
  ...workspace.threads.map((row) => ({ ...row, branch: workspace.branch })),
  ...(workspace.children ?? []).flatMap(threads),
];
const grouped = [
  ...inside.flatMap((project) => project.workspaces?.flatMap(threads) ?? project.threads ?? []),
  ...shelves.flatMap(([, row]) => row.thread ?? []),
];
const hit = (row: ThreadRow) => ({
  server: row.server, thread: row.thread, title: row.title, project: row.project, projectTitle: row.projectTitle,
  provider: row.providers[0], serverLabel: row.serverLabel, branch: row.branch,
  settled: row.section === "settled", time: row.time, pullRequest: row.pullRequest?.number, excerpt: [],
});

const numbered = (rows: [string, Row][]) => {
  let jump = 0;
  return new Map(rows.map(([key, row]) => [key, row.kind === "thread" && jump < 9 ? { ...row, jump: ++jump } : row]));
};

export function sampleSidebar(): SidebarData {
  const options = signal<Options | null>(null);
  const directory = signal(projects);
  const folders = (now: Options): [string, Row][] => {
    const pinned = new Set(directory().filter((entry) => entry.pinned).map((entry) => entry.key));
    const listed = inside.map((project) => ({ ...project, pinned: pinned.has(project.key) }));
    return [...levels(listed, now), ...shelves];
  };
  const flat = numbered(cards);
  const all = cards.flatMap(([, row]) => row.thread ?? []);
  const chats = () => options()?.byProject ? grouped : all;
  const rows = computed(() => {
    const now = options();
    if (now?.filter) return numbered(filtered(chats(), now.filter));
    return now?.byProject ? numbered(folders(now)) : flat;
  });
  const state: MenuState = {
    count: 1, pinned: 0, settled: 0, snoozed: 0, running: 0, canSnooze: true, untilPullRequest: null, canMarkUnread: 1, retitling: 0, grouped: 0, watching: 0,
    groups: [{ id: "g", name: "Release 2.0" }], title: "Refactor the event queue", branch: "refactor/queue", path: "C:/work/harbor-api", canMove: true, canMoveAway: true, canBecomeProject: false, autoSettles: true,
  };
  const details: Details = {
    title: "Refactor the event queue", project: "harbor", projectTitle: "harbor-api", server: "This computer", thisMachine: true,
    branch: "refactor/queue", worktree: "event-queue", provider: "claude", model: "Opus 5.6", account: "Work", earlier: ["Codex"], problem: "limit",
    pullRequests: [pull(42, "open", "passing"), pull(40, "merged")],
  };
  // A running thread, whose row keeps changing.
  const subagents = signal(2);
  setInterval(() => subagents.update((count) => 5 - count), 400);
  return {
    ...fixtureSidebar(),
    keys: () => [...rows().keys()],
    row: (key) => {
      const found = rows().get(key) ?? { kind: "divider", depth: 0 };
      const row = key === "local:run" && found.thread ? { ...found, thread: { ...found.thread, subagents: subagents() } } : found;
      const open = options()?.open;
      return row.thread && open?.server === row.thread.server && open.thread === row.thread.thread ? { ...row, thread: { ...row.thread, open: true } } : row;
    },
    dropWorkspace: (dragged, over, lower) => dropWorkspace(rows(), options()?.workspaceOrder ?? [], dragged, over, lower),
    summary: () => ({ empty: null, activity: activity(chats()) }),
    latest: (project) => {
      const row = chats().find((item) => item.project === project);
      return row ? { server: row.server, thread: row.thread } : null;
    },
    search: (query) => chats().filter((row) => row.title.toLowerCase().includes(query.trim().toLowerCase())).map(hit),
    recent: (count) => chats().slice(0, count).map(hit),
    projects: () => directory().map((project) => ({ ...project, chatCount: chats().filter((thread) => thread.project === project.key).length })),
    project: (key) => directory().find((project) => project.key === key),
    searchProjects: (query) => directory().filter((project) => project.title.includes(query.trim().toLowerCase())).map((project) => project.key),
    setProjectPinned: async (key, pinned) => {
      directory.update((entries) => entries.map((entry) => entry.key === key ? { ...entry, pinned } : entry));
    },
    setOptions: options.set,
    menu: (chats) => ({ ...state, count: chats.length, running: chats.filter((chat) => ["run", "child"].includes(chat.thread)).length, pinned: chats.filter((chat) => chat.thread === "pin").length }),
    details: (chat) => {
      if (chat.thread === "pin") return details;
      const row = chats().find((it) => it.server === chat.server && it.thread === chat.thread);
      return row ? {
        title: row.title, project: row.project, projectTitle: row.projectTitle, server: row.serverLabel,
        thisMachine: row.thisMachine, branch: row.branch, provider: row.providers[0], earlier: row.providers.slice(1).map((provider) => providerLabels[provider]),
        pullRequests: row.pullRequest ? [row.pullRequest] : [],
      } : null;
    },
  };
}

/** Two computers that are short, with their largest agents. */
export function sampleMachines(): Machines {
  const warning = signal<MachineWarning | null>({
    title: "2 machines need attention",
    problems: [
      { title: "Low on memory", text: "Agents may be slow or end by themselves. Stopping a large agent helps." },
      { title: "Almost out of disk space", text: "Agents may fail to save their work. Free up space on the disk." },
    ],
    machines: [
      {
        server: "local", label: "This computer", problems: "Low on memory",
        agents: [{ thread: "run", name: "Fix the flaky upload test", usage: "6.42 GB" }, { thread: "replay", name: "Replay last week's traffic", usage: "2.05 GB" }, { thread: null, name: "Codex (shared)", usage: "1.10 GB" }],
      },
      { server: "studio", label: "Studio", problems: "Almost out of disk space", agents: [] },
    ],
    ends: true,
  });
  return {
    warning,
    note: (chat) => (warning() && chat.thread === "run" ? "Using 6.42 GB while this machine is low on memory. Stopping it helps the rest." : undefined),
    hide: () => warning.set(null),
    stop: async () => null,
  };
}

export const sampleNews = (): AgentNews[] => [
  { key: "local/codex/required", about: "local/codex", kind: "required", provider: "codex", version: "0.61.0", message: "Vanish needs version 0.60 or newer." },
  { key: "local/claude/available", about: "local/claude", kind: "available", provider: "claude", version: "2.1.9" },
];
