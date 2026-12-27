// The thread panel over invented scripts and limits.
import { computed, signal, type Accessor } from "nsh";
import type { DevServer, FollowPanel, LoadRow, PanelLimit, PanelPullRequest, PanelTask, ThreadUsed } from "./data";
import { findProject, findThread, type ChatRef } from "../../shell/api";

const HOUR = 3_600_000;
const limit = (id: string, label: string, left: number, rest: Partial<PanelLimit> = {}): PanelLimit => ({
  id, label, left, tone: left <= 10 ? "error" : left <= 20 ? "warning" : null, ...rest,
});

const pull = (number: number, title: string, rest: Partial<PanelPullRequest> = {}): PanelPullRequest => ({
  number, title, url: `https://github.com/harbor/harbor/pull/${number}`, state: "open", watched: false, host: "github.com", repository: "harbor/harbor", ...rest,
});
const pullRequests = [
  pull(42, "Refactor the event queue", { checks: "passing", watched: true }),
  pull(40, "Split the queue from the scheduler", { state: "merged" }),
  pull(44, "Measure the queue under load", { state: "draft", checks: "pending" }),
];
const tasks: PanelTask[] = [
  { id: "read", text: "Read the callers of the queue", progress: "done", took: 74_000 },
  { id: "ring", text: "Replace the array with a ring buffer", progress: "done", took: 312_000 },
  { id: "drop", text: "Drop the oldest entry when the buffer is full, and count what was dropped", progress: "running" },
  { id: "tests", text: "Test wrap-around and overflow", progress: "pending" },
];

export const fixturePanel: FollowPanel = (beside) => {
  const from = Date.now();
  return computed(() => {
    const thread = beside.chat ? findThread(beside.chat) : undefined;
    if (beside.chat && !thread) return null;
    const project = findProject(beside.server, thread ? thread.projectId : beside.projectId);
    const provider = thread?.provider ?? null;
    return {
      thisMachine: true,
      reachable: true,
      folder: project?.path ?? null,
      scripts: project
        ? [
            { id: "setup", name: "Install", command: "pnpm install", icon: "configure" as const, onWorktree: true, stopOnSettle: false },
            { id: "dev", name: "Dev server", command: "pnpm dev", icon: "play" as const, onWorktree: false, stopOnSettle: true },
            { id: "test", name: "Tests", command: "pnpm test", icon: "test" as const, onWorktree: false, stopOnSettle: false },
          ]
        : [],
      primary: project ? "dev" : null,
      limits: thread && {
        provider,
        label: provider === "codex" ? "Codex" : provider === "antigravity" ? "Antigravity" : "Claude",
        limits: [
          limit("5h", "5h", 58, { pace: "on", timeLeft: 55, resetsAt: from + 2.7 * HOUR }),
          limit("weekly", "Weekly", 17, { pace: "ahead", timeLeft: 41, resetsAt: from + 69 * HOUR }),
        ],
        summary: [1],
        more: 0,
        weekly: true,
        notice: null,
      },
      pullRequests: beside.chat?.thread === "queue" ? pullRequests : [],
      tasks: beside.chat?.thread === "queue" ? tasks : [],
      context: thread && { used: 84_200, max: 200_000, percent: 42, input: 82_900, cached: 79_400, output: 1_300 },
    };
  });
};

export const fixtureServers = (chat: ChatRef): Accessor<DevServer[]> =>
  signal<DevServer[]>(
    chat.thread === "queue"
      ? [
          { key: "7312:5173", port: 5173, url: "http://localhost:5173/", process: "node", byAgent: true, pid: 7312 },
          { key: "9120:8080", port: 8080, url: "http://localhost:8080/", process: "harbor-api", byAgent: false, pid: 9120 },
        ]
      : [],
  );

const opus = { input: 61_200, cacheRead: 4_812_000, cacheWrite: 214_000, output: 48_300, thinking: 12_900 };
const haiku = { input: 18_400, cacheRead: 392_000, cacheWrite: 41_000, output: 6_100, thinking: 0 };

/** One chat used two models, one nothing yet, and one belongs to an account that may not be counted. */
export const fixtureUsed = (chat: ChatRef): Accessor<ThreadUsed> => {
  const nothing = { models: [], tokens: { input: 0, cacheRead: 0, cacheWrite: 0, output: 0, thinking: 0 }, partlyPriced: false, needsAccess: chat.thread === "flaky" };
  if (chat.thread !== "queue") return signal<ThreadUsed>(nothing);
  return signal<ThreadUsed>({
    models: [
      { key: "claude claude-opus-5-6", provider: "claude", model: "claude-opus-5-6", cost: 5.27, tokens: opus, unpricedTokens: 0 },
      { key: "claude claude-haiku-5-5", provider: "claude", model: "claude-haiku-5-5", cost: 0.14, tokens: haiku, unpricedTokens: 0 },
    ],
    cost: 5.41,
    tokens: { input: 79_600, cacheRead: 5_204_000, cacheWrite: 255_000, output: 54_400, thinking: 12_900 },
    partlyPriced: false,
    needsAccess: false,
  });
};

export const fixtureLoad = (): Accessor<LoadRow[]> =>
  signal<LoadRow[]>([
    { label: "CPU", used: 34, tone: null, value: "34%", hint: ["CPU: 34% used", "12 cores"] },
    { label: "Memory", used: 88, tone: "warning", value: "28.2 GB / 32.0 GB", hint: ["Memory: 88% used"] },
    { label: "Disk", used: 61, tone: null, value: "390 GB free", hint: ["Disk: 61% used"] },
    { label: "Disk I/O", used: 4, tone: null, value: "4%", hint: ["Work waited for the disk 4% of the time"] },
  ]);
