// The lines at the end of a chat by themselves, for their tests: storage "case" says which.
import "../../../shell/start";
import "../../../ui/fonts";
import "../../../shell/provide";
import { mount, signal, Storage, Text, View } from "nsh";
import type { ChatFeed, ChatState } from "vanish-native";
import type { ChatRef } from "../../../shell/api";
import { Now } from "../now";
import { openView } from "../view";

const minutes = (count: number) => Date.now() - count * 60_000;

const base: ChatState = {
  loaded: true,
  live: true,
  clockAhead: 0,
  deleted: false,
  hasEarlier: false,
  loadingEarlier: false,
  working: false,
  names: 0,
  queued: 0,
};

const cases: Record<string, Partial<ChatState>> = {
  needs: {
    needs: {
      title: "2 subagents need you",
      agents: true,
      chats: [
        { thread: "a", title: "Check the limits", question: false },
        { thread: "b", title: "Read the routes", question: true },
      ],
    },
  },
  stopping: { stop: { run: "r", since: minutes(0), unresponsive: false, canForce: true } },
  stuck: { stop: { run: "r", since: minutes(2), unresponsive: true, canForce: true } },
  background: {
    waiting: {
      title: "Waiting on 1 subagent and 1 command",
      yours: false,
      detail: "Check the limits, bun run dev",
      commands: false,
      startedAt: null,
      tasks: [
        { id: "a", kind: "subagent", title: "Check the limits", awaited: true, startedAt: minutes(3), thread: "a", needs: "approval", agent: { id: "a", title: "Check the limits", state: "waiting", detail: "Reads the proxy", startedAt: minutes(3), thread: "a" } },
        {
          id: "b",
          kind: "command",
          title: "bun run dev",
          awaited: false,
          startedAt: minutes(5),
          command: { item: "b", command: "bun run dev", output: { runs: [], plain: "Listening on 3000", cut: false }, exitCode: null, running: true, loading: false },
        },
      ],
    },
  },
  watched: {
    waiting: {
      title: "Waiting on 1 subagent and 1 pull request",
      yours: false,
      detail: null,
      commands: false,
      startedAt: null,
      tasks: [
        { id: "a", kind: "subagent", title: "Read the routes", awaited: true, startedAt: minutes(3), agent: { id: "a", title: "Read the routes", state: "idle", startedAt: minutes(3), endedAt: minutes(1), thread: "a" } },
        { id: "b", kind: "pullRequest", title: "#12", awaited: true, startedAt: minutes(5), link: "https://github.com/acme/harbor/pull/12", pull: { number: 12, repository: "acme/harbor", title: "Close idle connections", state: "open", head: "idle", base: "main", author: "ada", additions: 21, deletions: 4, checks: "failing", conflict: false, review: "changes-requested" } },
      ],
    },
  },
  one: { waiting: { title: "Running a command", yours: false, detail: null, commands: true, startedAt: minutes(1), tasks: [{ id: "a", kind: "command", title: "Command", awaited: false, startedAt: minutes(1) }] } },
  yours: { yours: { title: "Waiting on you", yours: true, detail: "Sign in to the shop", commands: false, startedAt: null, tasks: [{ id: "a", kind: "task", title: "Sign in to the shop", awaited: true, activity: "The page is open in your browser", startedAt: minutes(4) }] } },
  snoozed: { rest: { kind: "snoozed", at: Date.now() + 3 * 3_600_000 } },
  settled: { rest: { kind: "settled", at: minutes(125) } },
  woke: { rest: { kind: "woke", at: null } },
  behind: { live: false, error: "The server closed the connection." },
};

const state = signal<ChatState>({ ...base, ...cases[(await Storage.getItem("case")) ?? ""] });
const asked = signal<string[]>([]);
const ask = (what: string, next: Partial<ChatState>) => {
  asked.set([...asked(), what]);
  state.set({ ...state(), ...next });
  return Promise.resolve();
};

const feed = {
  state: () => state(),
  marks: () => [],
  forceStop: (run: string) => ask(`force ${run}`, { stop: null }).then(() => "The agent is still shutting down."),
  stop: () => ask("stop", { waiting: null }),
  resume: () => ask("resume", { rest: null }),
  reload: () => void ask("reload", { live: true, error: null }),
} as unknown as ChatFeed;

function Stand() {
  const chat: ChatRef = { server: "local", thread: "queue" };
  const view = { ...openView(chat, new Proxy(feed, { get: (own, key) => Reflect.get(own, key) ?? (() => []) }), true), state };
  return (
    <View class="flex-1 justify-end bg-background p-4">
      <Text>{asked().join(", ")}</Text>
      <Now view={view} />
    </View>
  );
}

mount(Stand);
