// Invented scheduled tasks.
import type { TaskDraft, TaskList, TaskRow, TasksModule } from "vanish-native";

const HOUR = 3_600_000;
const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

export interface TasksScenario {
  /** Tasks to show; without it, three. */
  tasks?: TaskRow[];
  error?: string;
  fails?: string;
}

const three = (): TaskRow[] => {
  const now = Date.now();
  return [
    { id: "nightly", title: "Nightly dependency check", prompt: "Update outdated dependencies and open a PR if tests pass.", enabled: true, project: "harbor", projectTitle: "harbor-api", schedule: "Daily at 02:00", webhook: false, next: now + 5 * HOUR, run: "succeeded", error: null, chat: null, madeIn: null },
    { id: "triage", title: "Triage new issues", prompt: "Label and summarize issues opened since yesterday.", enabled: true, project: "harbor", projectTitle: "harbor-api", schedule: "Weekdays at 09:30", webhook: false, next: now + 12 * HOUR, run: "failed", error: "The model is out of usage until 14:00.", chat: { thread: "queue", title: "Refactor the event queue" }, madeIn: null },
    { id: "deploy", title: "Deploy failed", prompt: "Handle this webhook:\n{{body}}", enabled: false, project: "harbor", projectTitle: "harbor-api", schedule: "On webhook", webhook: true, next: null, run: "never", error: null, chat: null, madeIn: null, address: "http://127.0.0.1:3773/hooks/tasks/deploy/8c1f", addressNote: "Only programs on this computer reach this address." },
  ];
};

const empty = (project: string | null): TaskDraft => ({
  id: null, title: "", prompt: "", enabled: true, kind: "time", minutes: "15", time: "09:00", date: "", weekdays: [1, 2, 3, 4, 5],
  project: project ?? "", chat: "", thread: "new", steer: false, place: "worktree", branch: "", fromOrigin: true, checkout: "",
  model: { instanceId: "claudeAgent", model: "claude-sonnet-5" }, gate: "",
  signed: false, signatureHeader: "x-hub-signature-256", signaturePrefix: "sha256=", signatureEncoding: "hex", secret: "", secretSaved: false,
  repeatKey: "", joinKey: "", joinSeconds: "", filters: [],
});

const label = (draft: TaskDraft) =>
  draft.kind === "webhook" ? "On webhook" : draft.kind === "interval" ? `Every ${draft.minutes} min` : draft.kind === "once" ? `Once, ${draft.date} ${draft.time}` : draft.weekdays.length === 7 ? `Daily at ${draft.time}` : draft.weekdays.length === 5 ? `Weekdays at ${draft.time}` : `${draft.weekdays.length} days at ${draft.time}`;

export function fixtureTasks(scenario: TasksScenario = {}): TasksModule {
  const lists = new Map<string, TaskList>();
  const listeners = new Set<{ server: string; listener: (list: TaskList | null) => void }>();
  const now = (server: string) => {
    if (!lists.has(server)) lists.set(server, { tasks: scenario.tasks ?? three(), zone: null, error: scenario.error ?? null });
    return lists.get(server)!;
  };
  const put = (server: string, tasks: TaskRow[]) => {
    lists.set(server, { ...now(server), tasks });
    for (const entry of listeners) if (entry.server === server) entry.listener(now(server));
  };
  const work = async () => {
    await wait(20);
    if (scenario.fails) throw new Error(scenario.fails);
  };
  const change = (server: string, id: string, next: Partial<TaskRow>) => put(server, now(server).tasks.map((task) => (task.id === id ? { ...task, ...next } : task)));
  return {
    now,
    onChange(server, listener) {
      const entry = { server, listener };
      listeners.add(entry);
      return () => {
        listeners.delete(entry);
      };
    },
    draft(server, id = null, project = null) {
      if (id === null) return empty(project);
      const task = now(server).tasks.find((entry) => entry.id === id);
      return task ? { ...empty(task.project), id, title: task.title, prompt: task.prompt, enabled: task.enabled, kind: task.webhook ? "webhook" : "time", time: /(\d\d:\d\d)/.exec(task.schedule)?.[1] ?? "09:00" } : null;
    },
    problem(_server, draft) {
      if (!draft.title.trim()) return { field: "title", index: 0, text: "Give the task a title." };
      if (!draft.project) return { field: "project", index: 0, text: "Choose the project it works in." };
      if (!draft.prompt.trim()) return { field: "prompt", index: 0, text: "Write what the agent should do." };
      if (draft.kind === "webhook" && draft.filters.some((filter) => !filter.path.trim())) return { field: "filter", index: draft.filters.findIndex((filter) => !filter.path.trim()), text: "Give a path under body, headers or query." };
      return null;
    },
    async save(server, draft) {
      await work();
      const old = now(server).tasks.find((task) => task.id === draft.id);
      const next: TaskRow = {
        id: draft.id ?? `t${now(server).tasks.length + 1}`, title: draft.title, prompt: draft.prompt, enabled: draft.enabled, project: draft.project, projectTitle: draft.project,
        schedule: label(draft), webhook: draft.kind === "webhook", next: draft.kind === "webhook" ? null : Date.now() + HOUR, run: old?.run ?? "never", error: null, chat: old?.chat ?? null, madeIn: null,
        address: draft.kind === "webhook" ? "http://127.0.0.1:3773/hooks/tasks/new/1a2b" : null, addressNote: null,
      };
      put(server, old ? now(server).tasks.map((task) => (task === old ? next : task)) : [...now(server).tasks, next]);
    },
    async setEnabled(server, id, enabled) {
      await work();
      change(server, id, { enabled });
    },
    async run(server, id) {
      await work();
      change(server, id, { run: "running" });
    },
    async remove(server, id) {
      await work();
      put(server, now(server).tasks.filter((task) => task.id !== id));
    },
    async newAddress(server, id) {
      await work();
      change(server, id, { address: "http://127.0.0.1:3773/hooks/tasks/deploy/new" });
    },
    async deliveries() {
      await work();
      return [
        { id: "d2", label: "Ran", tone: "success", method: "POST", at: Date.now() - 1.1 * HOUR, note: null },
        { id: "d1", label: "Filtered", tone: "outline", method: "POST", at: Date.now() - 3.1 * HOUR, note: "body.action does not equal failed" },
      ];
    },
    async delivery(_server, _id, delivery) {
      await wait(20);
      return { label: delivery === "d2" ? "Ran" : "Filtered", tone: delivery === "d2" ? "success" : "outline", method: "POST", at: Date.now() - HOUR, verified: true, error: null, promptTitle: "Prompt sent to the agent", prompt: 'Handle this webhook:\n{"action":"failed"}', missing: "", headers: "content-type: application/json\nx-delivery: 42", query: "", body: '{"action":"failed"}', bodyCut: false };
    },
  };
}
