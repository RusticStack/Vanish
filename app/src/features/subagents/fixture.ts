// Invented relatives of the fixture's chat "Refactor the event queue": a fork, agents that work and
// that are done, a workflow and a side chat. Every other chat has none.
import { computed, host, signal, untracked } from "nsh";
import type { AgentsAtWork, AgentsSummary, ChatFamily, FamilyRow, SideThread } from "vanish-native";
import type { FixtureClient } from "../../fixtures";
import { client, type ChatRef, type Thread } from "../../shell/api";
import type { Agents, AtWork, Family } from "./data";

const MINUTE = 60_000;
const start = Date.now();

const row = (key: string, title: string, rest: Partial<FamilyRow> = {}): FamilyRow => ({
  key, title, depth: 0, kind: "agent", thread: key, provider: "claude", status: "Done", tone: "done", cached: false, children: 0, places: [], settled: 0, members: 0, ...rest,
});
const busy = (minutes: number): Partial<FamilyRow> => ({ status: "Running", tone: "busy", started: start - minutes * MINUTE, stops: "agent" });
const done = (minutes: number, since: number): Partial<FamilyRow> => ({ started: start - (since + minutes) * MINUTE, ended: start - since * MINUTE, updated: start - since * MINUTE });

const reader = row("agent-reader", "Read the queue's callers", { ...busy(4), role: "Explore", model: "Haiku 5.5", effort: "High", usage: "12 tools · 45k tokens", detail: "Reading src/queue/worker.ts" });
const tester = row("agent-tester", "Write tests for retries", {
  ...busy(1), provider: "codex", model: "GPT-5.5", branch: "queue-retries", children: 1, detail: "Running 14 tests",
  places: [{ label: "Branch", value: "queue-retries" }],
});
const asks = row("agent-asks", "Check the migration", { status: "Running", tone: "busy", attention: "Needs approval", started: start - 2 * MINUTE, depth: 1, stops: "agent", model: "Haiku 5.5" });
const review = row("agent-review", "Review the public API", { ...done(3, 12), model: "Opus 5.6", detail: "Three names could be shorter; nothing breaks." });
const broken = row("agent-broken", "Measure the old queue", {
  ...done(1, 25), status: "Failed", tone: "failed", detail: "The benchmark needs a database.",
  server: "tower", computer: "Tower", places: [{ label: "Computer", value: "Tower" }],
});

const started = row("release-notes", "Write the release notes", { ...busy(2), kind: "started", model: "Sonnet 5.6", effort: "Medium" });
const whyRing = row("why-ring", "Why a ring buffer?", { kind: "sideChat", provider: null, status: "Done" });

const steps = (open: ReadonlyMap<string, boolean>): FamilyRow[] => {
  const shown = open.get("flow") ?? true;
  const checks = open.get("flow/1") ?? true;
  return [
    row("flow", "Compare three designs", { ...busy(6), kind: "workflow", thread: "flow", open: shown, stops: "workflow", model: "Opus 5.6" }),
    ...(shown
      ? [
          row("flow/0", "Sketch", { kind: "phase", depth: 1, thread: null, open: open.get("flow/0") ?? false, settled: 3, members: 3, ...done(2, 4) }),
          row("flow/1", "Check", { ...busy(3), kind: "phase", depth: 1, thread: null, open: checks, settled: 1, members: 2, stops: null }),
          ...(checks
            ? [
                row("flow/1/a", "Ring buffer", { ...busy(3), kind: "member", depth: 1, thread: null, stops: null, usage: "7 tools · 31k tokens", detail: "Counting copies" }),
                row("flow/1/b", "Linked list", { ...done(2, 1), kind: "member", depth: 1, detail: "Slower by a third." }),
              ]
            : []),
        ]
      : []),
  ];
};

const none: ChatFamily = { chats: [], active: [], previous: [], sideChats: [], running: 0, runningSideChats: 0, canDisconnect: false, hasAgents: false, incomplete: false };
const has = (chat: ChatRef) => chat.thread === "queue";

function folds() {
  const open = signal<ReadonlyMap<string, boolean>>(new Map());
  const stopped = signal<ReadonlySet<string>>(new Set());
  const halt = (rows: FamilyRow[]) => rows.map((item) => (stopped().has(item.key) ? { ...item, status: "Stopped", tone: "quiet" as const, attention: null, ended: start, stops: null } : item));
  return {
    open,
    halt,
    toggle: (key: string, on: boolean) => open.update((all) => new Map(all).set(key, on)),
    stop: async (key: string) => void stopped.update((all) => new Set(all).add(key)),
  };
}

export function fixtureFamily(chat: ChatRef): Family {
  const { open, halt, toggle, stop } = folds();
  return {
    state: computed(() =>
      has(chat)
        ? {
            chats: halt([started, row("deploy", "Deploy script for the staging server", { kind: "fork", thread: "deploy", provider: null, status: "Idle", tone: "quiet" })]),
            active: halt([reader, tester, ...steps(open())]),
            previous: [review, broken],
            sideChats: [whyRing],
            running: halt([reader, tester, ...steps(untracked(open)).slice(0, 1)]).filter((item) => item.tone === "busy").length,
            runningSideChats: 0,
            canDisconnect: true,
            hasAgents: true,
            incomplete: false,
          }
        : none,
    ),
    toggle,
    stop,
    mergeBack: async () => {},
    disconnect: async () => {},
  };
}

/** What a test can do to a chat while the app runs: `app.host.send("agents", change)`. */
export interface AgentsChange {
  thread: string;
  /** The names of all agents that work for it now. */
  working?: readonly string[];
  status?: Thread["status"];
}

const sent = signal<ReadonlyMap<string, readonly string[]>>(new Map());
host.on("agents", (data) => {
  const { thread, working, status } = data as unknown as AgentsChange;
  if (working) sent.update((all) => new Map(all).set(thread, working));
  if (status) void (client() as FixtureClient).change({ server: "local", thread }, { status });
});
const sentTo = (chat: ChatRef) => (sent().get(chat.thread) ?? []).map((name) => row(name, name, { ...busy(0), detail: "Looking around" }));

export function fixtureAgents(chat: ChatRef): Agents {
  const { open, halt, toggle, stop } = folds();
  const all = computed(() => halt(has(chat) ? [tester, asks, reader, ...steps(open()), review, broken] : sentTo(chat)));
  const find = (key: string) => all().find((item) => item.key === key);
  const summary = computed<AgentsSummary>(() => (has(chat) ? { text: "4 working · 3 done · 1 failed", total: 8, incomplete: false } : { text: `${all().length} working`, total: all().length, incomplete: false }));
  return {
    rows: { keys: () => all().map((item) => item.key), row: (key) => find(key)!, find },
    summary,
    failed: () => false,
    retry() {},
    toggle,
    stop,
  };
}

export function fixtureAtWork(chat: ChatRef): AtWork {
  const { open, halt, stop } = folds();
  const all = () => (has(chat) ? [tester, asks, reader, ...steps(open()), started] : sentTo(chat));
  const rows = computed(() => halt(all()).filter((item) => item.tone === "busy" && item.kind !== "phase"));
  return { state: computed<AgentsAtWork>(() => ({ known: true, rows: rows() })), stop };
}

/** The fixture has no chats for them, but their tabs open. */
export function fixtureSideThread(chat: ChatRef): SideThread | null {
  const about = { parent: "queue", used: true };
  if (chat.thread === whyRing.key) return { ...about, row: whyRing };
  const agent = [reader, tester, asks, review, broken].find((item) => item.key === chat.thread);
  return agent ? { ...about, row: { ...agent, depth: 0 } } : null;
}
