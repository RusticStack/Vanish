// Invented data behind the composer's interface, for tests and pictures.
import { batch, host, signal, Storage, untracked, type Signal } from "nsh";
import { Live } from "vanish-native";
import type { FixtureClient } from "../../fixtures";
import { chatKey, client, findThread, type ChatRef } from "../../shell/api";
import type {
  AgentRequest,
  ApprovalDecision,
  Attachment,
  Composing,
  ContextPart,
  ContextUse,
  Files,
  Goal,
  InteractionMode,
  Model,
  ModelOption,
  ModelSelection,
  Notice,
  Outgoing,
  ProviderInstance,
  QueuedMessage,
  Reach,
  RuntimeMode,
  SlotFiles,
  Stashed,
  Suggestion,
  Target,
  AgentLine,
  Turn,
} from "./data";

const contextParts: readonly ContextPart[] = [
  { name: "Messages", tokens: 36_400, items: [] },
  { name: "System tools", tokens: 13_250, items: [] },
  { name: "MCP tools", tokens: 6_300, items: [{ name: "github", tokens: 4_100 }, { name: "orchard-notes", tokens: 2_200 }] },
  { name: "Memory files", tokens: 2_900, items: [{ name: "orchard/CLAUDE.md", tokens: 2_100 }, { name: ".claude/CLAUDE.md", tokens: 800 }] },
  { name: "Skills", tokens: 2_150, items: [] },
];
const HOUR = 3_600_000;
const NOW = Date.UTC(2026, 11, 23, 12, 0, 0);

const effort = (levels: readonly string[], defaultValue: string): ModelOption => ({
  id: "effort",
  label: "Reasoning",
  type: "select",
  role: "reasoning",
  choices: levels.map((level) => ({ id: level, label: { xhigh: "Extra high" }[level] ?? level[0]!.toUpperCase() + level.slice(1), description: null })),
  defaultValue,
});

const fast: ModelOption = { id: "fastMode", label: "Fast mode", type: "boolean", role: null, choices: [], defaultValue: "false" };
const contextSize: ModelOption = {
  id: "contextWindow",
  label: "Context window",
  type: "select",
  role: null,
  choices: [
    { id: "200k", label: "200k", description: null },
    { id: "1m", label: "1M", description: "Uses more of the limit" },
  ],
  defaultValue: "200k",
};

const model = (slug: string, name: string, options: ModelOption[], rest: Partial<Model> = {}): Model => ({
  slug,
  name,
  isNew: false,
  isLegacy: false,
  options,
  ...rest,
});

const claudeEffort = effort(["low", "medium", "high", "xhigh", "max"], "high");
const codexEffort = effort(["low", "medium", "high", "xhigh"], "medium");

const providers: ProviderInstance[] = [
  {
    instanceId: "claude",
    driver: "claude",
    label: "Claude",
    problem: null,
    models: [
      model("claude-opus-5-6", "Opus 5.6", [claudeEffort, contextSize, fast], { isNew: true }),
      model("claude-sonnet-5-6", "Sonnet 5.6", [claudeEffort, contextSize]),
      model("claude-haiku-5-5", "Haiku 5.5", []),
      model("claude-opus-4-8", "Opus 4.8", [claudeEffort], { isLegacy: true }),
    ],
    runtimeModes: ["approval-required", "auto-accept-edits", "auto", "full-access"],
    supportsPlan: true,
    limits: [
      { id: "5h", label: "5-hour limit", usedPercent: 42, resetsAt: NOW + 2.2 * HOUR },
      { id: "week", label: "Weekly limit", usedPercent: 71, resetsAt: NOW + 70 * HOUR },
    ],
  },
  {
    instanceId: "claude-work",
    driver: "claude",
    label: "Claude (work)",
    problem: "Not signed in",
    models: [model("claude-opus-5-6", "Opus 5.6", [claudeEffort])],
    runtimeModes: ["approval-required", "auto-accept-edits", "auto", "full-access"],
    supportsPlan: true,
    limits: [],
  },
  {
    instanceId: "codex",
    driver: "codex",
    label: "Codex",
    problem: null,
    models: [
      model("gpt-6.3-astra", "GPT-6.3 Astra", [codexEffort, fast], { isNew: true }),
      model("gpt-6-astra", "GPT-6 Astra", [codexEffort, fast]),
      model("gpt-6-luna", "GPT-6 Luna", [codexEffort]),
    ],
    runtimeModes: ["approval-required", "auto-accept-edits", "full-access"],
    supportsPlan: true,
    limits: [{ id: "5h", label: "5-hour limit", usedPercent: 12, resetsAt: NOW + 4 * HOUR }],
  },
  {
    instanceId: "antigravity",
    driver: "antigravity",
    label: "Antigravity",
    problem: null,
    models: [model("antigravity-default", "Default", []), model("gemini-4-pro", "Gemini 4 Pro", [])],
    runtimeModes: ["approval-required", "full-access"],
    supportsPlan: false,
    limits: [],
  },
];

const files = [
  "src/limits.ts",
  "src/routes/public.ts",
  "src/routes/admin.ts",
  "src/queue/worker.ts",
  "src/queue/index.ts",
  "tests/limits.test.ts",
  "docs/setup.md",
  "package.json",
  "README.md",
];

const skills = [
  ["review-changes", "Reads the open changes and lists what to fix", "Project"],
  ["release-notes", "Writes the notes for the next release", "Personal"],
  ["write-tests", "Adds tests for the behavior that changed", "Project"],
] as const;

const commands = [
  ["/model", "Switch the model of this chat", "model"],
  ["/side", "Ask something in a side chat", "side"],
  ["/fork", "Continue in a new chat from the last answer", "fork"],
  ["/clear", "Start fresh; earlier messages stay visible", "clear"],
  ["/secret", "Add a key or password, kept out of the chat", "secret"],
  ["/compact", "Summarize the conversation so far", null],
  ["/goal", "Work until a goal is reached", null],
] as const;

const none = { problem: null, approval: null, question: null, plan: null, secret: null, handoff: null };

const PATCH = `diff --git a/src/limits.ts b/src/limits.ts
--- a/src/limits.ts
+++ b/src/limits.ts
@@ -1,10 +1,13 @@
 import { store } from "./store";
 
-const LIMIT = 100;
+const LIMITS = { public: 60, admin: 600 } as const;
+
+export type Route = keyof typeof LIMITS;
 
-export async function allow(key: string) {
-  const used = await store.increment(key);
-  return used <= LIMIT;
+/** Whether one more request of this key is within its limit. */
+export async function allow(key: string, route: Route) {
+  const used = await store.increment(\`\${route}:\${key}\`);
+  return used <= LIMITS[route];
 }
 
 export const window = 60_000;
`;

const allowOptions = [
  { decision: "accept", label: "Allow once", warning: null },
  { decision: "acceptForSession", label: "Always allow this session", warning: null },
  { decision: "decline", label: "Decline", warning: null },
  { decision: "cancel", label: "Decline and stop", warning: null },
] as const;

const asks = {
  command: (chat: ChatRef): AgentRequest => ({
    ...none,
    id: "ask-command",
    chat,
    from: null,
    approval: {
      title: "Command approval",
      appName: null,
      text: "npm run migrate -- --to 0042_rate_limits",
      language: "bash",
      marks: [],
      patch: null,
      reason: "Creates the table that counts requests.",
      whyAsked: null,
      options: allowOptions,
      supportsFeedback: true,
    },
  }),
  edit: (chat: ChatRef): AgentRequest => ({
    ...none,
    id: "ask-edit",
    chat,
    from: "Write the limiter",
    approval: {
      title: "File change approval",
      appName: null,
      text: "src/limits.ts",
      language: null,
      marks: [],
      patch: PATCH,
      reason: null,
      whyAsked: null,
      options: allowOptions,
      supportsFeedback: true,
    },
  }),
  question: (chat: ChatRef): AgentRequest => ({
    ...none,
    id: "ask-question",
    chat,
    from: null,
    question: {
      dismissible: false,
      questions: [
        {
          id: "where",
          header: "Sidebar",
          question: "Where should the width of the sidebar be kept?",
          options: [
            { label: "On this device", description: "Each computer keeps its own width", value: "device", preview: null },
            { label: "On the server", description: "The same width everywhere", value: "server", preview: null },
          ],
          multiSelect: false,
          minSelections: null,
          allowCustomAnswer: true,
          required: null,
        },
        {
          id: "browsers",
          header: "Tests",
          question: "Which window sizes should the test cover?",
          options: [
            { label: "Narrow", description: "640 points", value: "640", preview: null },
            { label: "Default", description: "1100 points", value: "1100", preview: null },
            { label: "Wide", description: "1920 points", value: "1920", preview: null },
          ],
          multiSelect: true,
          minSelections: 2,
          allowCustomAnswer: true,
          required: null,
        },
      ],
    },
  }),
  plan: (chat: ChatRef): AgentRequest => ({
    ...none,
    id: "ask-plan",
    chat,
    from: null,
    plan: {
      title: "Move the queue to its own worker",
      markdown:
        "The queue runs inside the web process today, so a slow job delays requests.\n\n1. Add `src/queue/worker.ts` with its own entry point.\n2. Move `drain()` there and keep `enqueue()` where it is.\n3. Start the worker from `npm run dev`.\n4. Cover a crash in the middle of a job with a test.\n\n**Not included:** retries with a delay.",
    },
  }),
  secret: (chat: ChatRef): AgentRequest => ({
    ...none,
    id: "ask-secret",
    chat,
    from: null,
    secret: {
      label: "STRIPE_TEST_KEY",
      reason: "The payment tests call the test mode of Stripe.",
      url: "https://dashboard.stripe.com/test/apikeys",
      fields: [{ name: "value", label: "STRIPE_TEST_KEY", placeholder: "sk_test_…", secret: true, optional: false }],
      toFile: true,
    },
  }),
};

const queued = (runId: string, text: string): QueuedMessage => ({
  runId,
  text,
  attachments: [],
  from: null,
  automation: null,
  runtimeMode: null,
  interactionMode: null,
  held: null,
  saving: false,
});

const idle: Turn = { phase: "idle", canSteer: false, stopTimedOut: false, canResume: false };
const running: Turn = { phase: "running", canSteer: true, stopTimedOut: false, canResume: false };

/** One target's data as signals a test can set. */
interface FixtureComposing extends Composing {
  target: Target;
  /** What the shell does with the files of a new chat that goes to another project. */
  moveTo(target: Target): void;
  set: {
    connected: Signal<boolean>;
    server: Signal<Reach>;
    nextPrompt: Signal<string | null>;
    skillsRead: Signal<string | null>;
    /** The skills of the chat's folder. */
    skills: Signal<readonly (readonly [name: string, detail: string, scope: string])[]>;
    blocked: Signal<string | null>;
    agent: Signal<AgentLine | null>;
    turn: Signal<Turn>;
    requests: Signal<readonly AgentRequest[]>;
    queue: Signal<readonly QueuedMessage[]>;
    goal: Signal<Goal | null>;
    notices: Signal<readonly Notice[]>;
    context: Signal<ContextUse | null>;
    parts: Signal<readonly ContextPart[] | null>;
    compaction: Signal<number | null>;
    attachments: Signal<readonly Attachment[]>;
    runtimeMode: Signal<RuntimeMode>;
    interactionMode: Signal<InteractionMode>;
  };
  failNext(text: string, away?: boolean): void;
}

/** What a test can do to a chat while the app runs: `app.host.send("composer", change)`. */
export interface FixtureChange {
  /** The thread's id; left out, the new chat. */
  thread?: string;
  /** One more request of this kind. */
  ask?: keyof typeof asks;
  /** The next command fails with this text. */
  fail?: string;
  holdReply?: boolean;
  /** The computer goes away under the next command. */
  away?: boolean;
  set?: { [K in keyof FixtureComposing["set"]]?: ReturnType<FixtureComposing["set"][K]> };
}

/** The storage entry with every command that went out, for tests. */
const SENT = "fixture.composer.sent";
const record: { command: string; value: unknown }[] = [];
let heldReply: Promise<void> | null = null;
let releaseReply: (() => void) | null = null;

host.on("composer", (data) => {
  const change = data as FixtureChange;
  const chat = change.thread ? { server: "local", thread: change.thread } : null;
  const target = [...open.values()].find((item) => item.target.chat?.thread === change.thread);
  if (!target) return;
  if (change.fail) target.failNext(change.fail, change.away);
  if (change.holdReply && !heldReply) heldReply = new Promise((resolve) => { releaseReply = resolve; });
  if (change.holdReply === false) {
    releaseReply?.();
    releaseReply = null;
    heldReply = null;
  }
  if (change.ask && chat) {
    const request = asks[change.ask](chat);
    target.set.requests.update((list) => [...list, { ...request, id: `${request.id}-${list.length + 1}` }]);
  }
  for (const [key, value] of Object.entries(change.set ?? {})) (target.set[key as keyof FixtureComposing["set"]] as Signal<unknown>).set(value);
});

const open = new Map<string, FixtureComposing>();
interface Attempt {
  message: Omit<Outgoing, "resume"> & { id: string };
  files: string[];
  models: readonly ModelSelection[];
}
const attempts = new Map<string, Attempt>();
const PENDING = "fixture.composer.pending.";
// Prompts put aside are the same in every chat.
const stashed = signal<readonly Stashed[]>([]);
const texts = new Map<string, string>();
let made = 0;

const keyOf = (target: Target) => (target.chat ? chatKey(target.chat) : `new/${target.server}/${target.projectId ?? ""}`);

/** Stand in for the native journal when a phone test reopens an offline draft. */
export async function recoverFixture(target: Target) {
  const key = keyOf(target);
  const stored = await Storage.getItem(PENDING + key);
  if (!stored || attempts.has(key)) return null;
  const { attempt, attachments } = JSON.parse(stored) as { attempt: Attempt; attachments: Attachment[] };
  attempts.set(key, attempt);
  const { set } = fixtureComposing(target);
  set.connected.set(false);
  set.attachments.set(attachments);
  const { id, text, contexts, freshContext } = attempt.message;
  const models = attempt.models.map((model) => ({ ...model, options: [...model.options] }));
  return { id, text, contexts, freshContext, models, restored: true, arrived: false, missingFiles: false, deferred: true };
}

function start(target: Target): Partial<Record<"turn" | "requests" | "queue" | "goal" | "context", unknown>> {
  const chat = target.chat;
  switch (chat?.thread) {
    case "flaky":
      return {
        turn: running,
        queue: [queued("q1", "Then run the whole suite twice"), queued("q2", "And write down which tests were slow")],
        goal: { title: "Pursuing goal", objective: "The upload test passes 50 times in a row", progress: "48k / 200k tokens · 6m · 3 checks", active: true, canResume: false, canClear: true },
        context: { usedTokens: 48_200, maxTokens: 272_000, tellsParts: false },
      };
    case "limits":
      return { turn: running, requests: [asks.command(chat), asks.edit(chat)], context: { usedTokens: 141_000, maxTokens: 200_000, tellsParts: false } };
    case "theme":
      return { turn: running, requests: [asks.question(chat)], context: { usedTokens: 22_000, maxTokens: 200_000, tellsParts: false } };
    case "seed":
      return { turn: { ...idle, canResume: true } };
    default:
      return chat ? { context: { usedTokens: 61_000, maxTokens: 200_000, tellsParts: true } } : {};
  }
}

function create(target: Target): FixtureComposing {
  const from = start(target);
  const set: FixtureComposing["set"] = {
    connected: signal(true),
    server: signal<Reach>({ label: "Workstation", givenUp: false, reason: "The connection was refused", remote: true }),
    nextPrompt: signal<string | null>(null),
    skillsRead: signal<string | null>(null),
    skills: signal<readonly (readonly [string, string, string])[]>(skills),
    blocked: signal<string | null>(null),
    agent: signal<AgentLine | null>(null),
    turn: signal((from.turn as Turn | undefined) ?? idle),
    requests: signal((from.requests as AgentRequest[] | undefined) ?? []),
    queue: signal((from.queue as QueuedMessage[] | undefined) ?? []),
    goal: signal((from.goal as Goal | undefined) ?? null),
    notices: signal<readonly Notice[]>([]),
    context: signal((from.context as ContextUse | undefined) ?? null),
    parts: signal<readonly ContextPart[] | null>(contextParts),
    compaction: signal<number | null>(null),
    attachments: signal<readonly Attachment[]>([]),
    runtimeMode: signal<RuntimeMode>("full-access"),
    interactionMode: signal<InteractionMode>("default"),
  };
  const { runtimeMode, interactionMode } = set;
  const thread = target.chat ? findThread(target.chat) : undefined;
  const driver = thread?.provider ?? "claude";
  const instance = providers.find((item) => item.driver === driver)!;
  const selection = signal<ModelSelection | null>({ instanceId: instance.instanceId, model: instance.models[0]!.slug, options: [] });
  const favorites = signal<readonly string[]>(["claude/claude-opus-5-6"]);
  let failure: { text: string; away: boolean } | null = null;

  const command = async (name: string, value: unknown) => {
    if (Live.inSample()) return;
    record.push({ command: name, value });
    void Storage.setItem(SENT, JSON.stringify(record));
    await Promise.resolve();
    if (failure !== null) {
      const { text, away } = failure;
      failure = null;
      if (away) {
        // A lost connection is noticed late.
        await new Promise((done) => setTimeout(done, 200));
        set.connected.set(false);
      }
      throw new Error(text);
    }
    if (heldReply) await heldReply;
  };
  const resolved = (id: string) => set.requests.update((list) => list.filter((request) => request.id !== id));
  const respond = async (name: string, request: AgentRequest, value: unknown) => {
    await command(name, { request: request.id, value });
    resolved(request.id);
    if (Live.inSample() && target.chat && !untracked(set.requests).length) {
      set.turn.set(idle);
      await (client() as FixtureClient).change(target.chat, { attention: null, status: "done" });
    }
  };

  const filesIn = (list: Signal<readonly Attachment[]>): Files => ({
    attachments: list,
    attach: async (added) => {
      const folders = added.flatMap((file) => ("path" in file && !/\.[^\\/]+$/.test(file.path) ? [file.path] : []));
      for (const file of added) {
        if ("path" in file && folders.includes(file.path)) continue;
        made += 1;
        const name = "path" in file ? file.path.split(/[\\/]/).pop()! : "file" in file ? file.file.name : file.name;
        const size = "path" in file ? 24_600 : "file" in file ? file.file.size : "bytes" in file ? file.bytes.length : file.text.length;
        const image = /\.(png|jpe?g|gif|webp)$/i.test(name);
        if ("text" in file) texts.set(`file-${made}`, file.text);
        list.update((all) => [...all, { id: `file-${made}`, name, kind: image ? "image" : "file", sizeBytes: size, preview: image && "path" in file ? `file:///${file.path.replaceAll("\\", "/")}` : null, text: "text" in file, state: "ready", progress: null, problem: null }]);
      }
      return folders.map((path) => `[${path.split(/[\\/]/).pop()}](${path})`).join(" ");
    },
    detach: (id) => list.update((all) => all.filter((item) => item.id !== id)),
    retryAttachment: (id) => list.update((all) => all.map((item) => (item.id === id ? { ...item, state: "ready", problem: null } : item))),
    fileText: async (id) => ({ text: texts.get(id) ?? "", cut: false }),
  });
  const ownFiles = filesIn(set.attachments);
  const slots = new Map<string, Signal<readonly Attachment[]>>();
  const slotOf = (slot: string) => {
    let list = slots.get(slot);
    if (!list) slots.set(slot, (list = signal<readonly Attachment[]>([])));
    return list;
  };
  const filesOf = (slot: string): SlotFiles => ({
    ...filesIn(slotOf(slot)),
    editFileIds: () => untracked(slotOf(slot)).map((file) => file.id),
    clear: () => slotOf(slot).set([]),
    moveToMessage: () => {
      const files = untracked(slotOf(slot));
      slotOf(slot).set([]);
      if (files.length > 0) set.attachments.update((list) => [...list, ...files]);
    },
  });
  const namesIn = (slot: string) => untracked(slotOf(slot)).map((file) => file.name);

  return {
    target,
    set,
    failNext: (text, away = false) => {
      failure = { text, away };
    },
    connected: set.connected,
    server: set.server,
    reconnect: () => void command("reconnect", null),
    disconnect: () => command("disconnect", null),
    blocked: set.blocked,
    agent: set.agent,
    releaseSession: async (run) => {
      await command("releaseSession", run);
      if (set.agent()?.releaseAfterRun === run) {
        set.agent.set({ title: "Finished", detail: "Session released", tone: "finished", explanation: "Workstation · This chat has no provider session attached. Sending a message opens one again." });
      }
    },
    turn: set.turn,
    followUp: () => "steer",
    requests: set.requests,
    queue: set.queue,
    goal: set.goal,
    nextPrompt: set.nextPrompt,
    dismissNextPrompt: () => set.nextPrompt.set(null),
    notices: set.notices,
    context: set.context,
    compaction: set.compaction,
    providers: () => providers,
    favorites,
    setFavorite: async (id, on) => {
      favorites.update((all) => (on ? [...all, id] : all.filter((item) => item !== id)));
      await command("setFavorite", { id, on });
    },
    selection,
    runtimeMode,
    interactionMode,
    machines: () =>
      client()
        .connections()
        .map((connection) => ({
          server: connection.server,
          label: connection.label,
          connected: connection.connected,
          projectId: connection.server === target.server ? target.projectId : null,
        })),
    leastBusy: async () => null,
    moveTo: (to) => {
      const files = untracked(set.attachments);
      fixtureComposing(to).set.attachments.update((list) => [...list, ...files]);
      const attempt = attempts.get(keyOf(target));
      if (attempt) {
        attempts.set(keyOf(to), attempt);
        attempts.delete(keyOf(target));
        void Storage.removeItem(PENDING + keyOf(target));
      }
      set.attachments.set([]);
    },
    started: () => target.chat !== null,
    startLike: (chat) => {
      const like = open.get(keyOf({ ...target, chat }));
      if (like) untracked(() => batch(() => (selection.set(like.selection()), interactionMode.set(like.interactionMode()))));
    },
    canSwitchTo: (instanceId) => target.chat === null || providers.find((item) => item.instanceId === instanceId)?.driver === driver,
    history: async (before) => ["Add `clamp` next to `sum` and run the tests.", "What does the queue do on shutdown?"][before] ?? null,
    ...ownFiles,
    filesOf,
    storeSecret: async (name) => {
      await command("storeSecret", name);
      return `${name} (saved in \`key-2\`; read it inside commands and never print it)`;
    },
    modeLimits: async () => [],
    contextParts: async () => set.parts(),
    skillText: async (name) => `Do what ${name} says.`,
    pastedChat: () => null,
    onlyKey: (text) => {
      const value = /^\s*(?:\w+=)?(sk-[A-Za-z0-9-]{16,})\s*$/.exec(text)?.[1];
      return value ? { name: "OPENAI_API_KEY", value } : null;
    },
    hasKey: (text) => /\bsk-[A-Za-z0-9-]{16,}/.test(text),
    secure: async (text) => {
      await command("secure", null);
      return text.replace(/\bsk-[A-Za-z0-9-]{16,}/g, "OPENAI_API_KEY (saved in `key-1`; read it inside commands and never print it)");
    },
    skillsRead: set.skillsRead,
    workIn: () => {},
    suggest: async (marker, query, atStart) => {
      const wanted = query.toLowerCase();
      const has = (text: string) => text.toLowerCase().includes(wanted);
      const found: Suggestion[] = [];
      if (marker === "@") {
        for (const path of files.filter(has)) {
          const cut = path.lastIndexOf("/");
          found.push({ id: path, kind: "file", label: path.slice(cut + 1), detail: cut < 0 ? null : path.slice(0, cut), badge: null, insert: `@${path}`, action: null, disabled: null });
        }
      } else if (marker === "$" || marker === ":") {
        for (const [name, detail, scope] of untracked(set.skills).filter(([name]) => has(name)))
          found.push({ id: name, kind: "skill", label: name, detail, badge: scope, insert: `$${name}`, action: null, disabled: null });
      } else {
        for (const [name, detail, action] of commands.filter(([name, , action]) => has(name) && (atStart || action === "model" || action === "secret")))
          found.push({ id: name, kind: action ? "app" : "command", label: name, detail, badge: null, insert: action && action !== "side" ? "" : name, action, disabled: null });
      }
      return found;
    },
    setSelection: async (value) => {
      selection.set(value);
      await command("setSelection", value);
    },
    setRuntimeMode: async (value) => {
      runtimeMode.set(value);
      await command("setRuntimeMode", value);
    },
    setInteractionMode: async (value) => {
      interactionMode.set(value);
      await command("setInteractionMode", value);
    },
    stage: async ({ resume, ...message }, models, deferred) => {
      const key = keyOf(target);
      const saved = attempts.get(key);
      const attachments = untracked(set.attachments);
      const files = attachments.map((file) => file.preparedId ?? file.id);
      const same = saved && saved.message.text === message.text
        && JSON.stringify(saved.message.contexts) === JSON.stringify(message.contexts)
        && saved.files.length === files.length
        && saved.files.every((prepared, i) => files[i] === prepared);
      if (resume) {
        if (!same || saved.message.id !== resume) throw new Error("The draft has changed.");
        saved.message = { ...saved.message, wasAway: true };
        return resume;
      }
      const id = same && saved.message.freshContext === message.freshContext ? saved.message.id : crypto.randomUUID();
      const attempt = { message: { ...message, id }, files, models };
      attempts.set(key, attempt);
      if (deferred) await Storage.setItem(PENDING + key, JSON.stringify({ attempt, attachments }));
      return id;
    },
    send: async (id) => {
      const { message } = attempts.get(keyOf(target))!;
      if (message.id !== id) throw new Error("The message changed.");
      await command("send", message);
      attempts.delete(keyOf(target));
      void Storage.removeItem(PENDING + keyOf(target));
      set.attachments.set([]);
      if (message.delivery === "queue") {
        made += 1;
        set.queue.update((list) => [...list, queued(`queued-${made}`, message.text)]);
        return target.chat!;
      }
      if (Live.inSample()) return (client() as FixtureClient).sendSample(target.chat, target.projectId, message.text);
      if (target.chat) void (client() as FixtureClient).sentTo(target.chat);
      return target.chat ?? { server: target.server, thread: "docs" };
    },
    stop: async () => {
      set.turn.update((turn) => ({ ...turn, phase: "stopping" }));
      await command("stop", null);
    },
    sendToModels: async (id) => {
      const { message, models } = attempts.get(keyOf(target))!;
      if (message.id !== id) throw new Error("The message changed.");
      await command("sendToModels", { ...message, models: models.map((model) => model.model) });
      attempts.delete(keyOf(target));
      void Storage.removeItem(PENDING + keyOf(target));
      return models.map(() => null);
    },
    resume: async () => {
      await command("resume", null);
      set.turn.set(running);
    },
    sendQueued: async (runId) => {
      await command("sendQueued", runId);
      set.queue.update((list) => list.filter((item) => item.runId !== runId));
    },
    openQueued: (runId, slot) => {
      const message = untracked(set.queue).find((item) => item.runId === runId);
      if (!message) return null;
      slotOf(slot).set(message.attachments);
      return {
        text: message.text,
        contexts: [],
        selection: untracked(selection),
        modes: { runtimeMode: message.runtimeMode ?? untracked(runtimeMode), interactionMode: message.interactionMode ?? untracked(interactionMode) },
      };
    },
    closeQueued: (runId) => void command("closeQueued", runId),
    editQueued: async (runId, slot, edit) => {
      const attachments = untracked(slotOf(slot));
      await command("editQueued", { runId, ...edit, files: namesIn(slot) });
      const other = <T>(value: T | undefined, chat: T) => (value === undefined || value === chat ? null : value);
      const modes = edit.modes && { runtimeMode: other(edit.modes.runtimeMode, untracked(runtimeMode)), interactionMode: other(edit.modes.interactionMode, untracked(interactionMode)) };
      set.queue.update((list) => list.map((item) => (item.runId === runId ? { ...item, ...modes, text: edit.text, attachments } : item)));
    },
    moveQueued: async (runId, before) => {
      await command("moveQueued", { runId, before });
      set.queue.update((list) => {
        const moved = list.find((item) => item.runId === runId)!;
        const rest = list.filter((item) => item.runId !== runId);
        const at = before === null ? rest.length : rest.findIndex((item) => item.runId === before);
        return [...rest.slice(0, at), moved, ...rest.slice(at)];
      });
    },
    removeQueued: async (runId) => {
      await command("removeQueued", runId);
      set.queue.update((list) => list.filter((item) => item.runId !== runId));
    },
    decide: (request, decision: ApprovalDecision, feedback) => respond("decide", request, { decision, feedback }),
    answer: async (request, answers, files) => {
      const attached = Object.fromEntries(files.map(({ question, slot }) => [question, namesIn(slot)]));
      await respond("answer", request, files.length === 0 ? answers : { answers, files: attached });
      for (const { slot } of files) slotOf(slot).set([]);
    },
    dismissQuestion: (request) => respond("dismissQuestion", request, null),
    implement: async (request, newChat) => {
      await respond("implement", request, { newChat });
      return newChat ? { server: target.server, thread: "docs" } : null;
    },
    dismissPlan: (request) => respond("dismissPlan", request, null),
    answerSecret: (request, values) => respond("answerSecret", request, values === null ? null : Object.keys(values)),
    refreshHandoff: (request) => void command("refreshHandoff", request.id),
    answerHandoff: (request, selection, prompt, revision) => respond("answerHandoff", request, selection ? { selection, prompt, revision } : null),
    act: async (notice, action) => {
      await command("act", { notice, action });
      set.notices.update((list) => list.filter((item) => item.id !== notice));
    },
    setGoal: async (action) => {
      await command("setGoal", action);
      if (action === "clear") set.goal.set(null);
    },
    stashed,
    stash: async (text, slot) => {
      await command("stash", text);
      made += 1;
      const files = slot === null ? set.attachments : slotOf(slot);
      stashed.update((list) => [{ id: `stash-${made}`, snippet: text.slice(0, 90), files: untracked(files).length, at: Date.now() }, ...list]);
      texts.set(`stash-${made}`, text);
      files.set([]);
      return `stash-${made}`;
    },
    unstash: async (id) => {
      await command("unstash", id);
      return { text: texts.get(id) ?? "", generation: id, files: untracked(set.attachments).length, missing: [] };
    },
    finishUnstash: async (id) => {
      stashed.update((list) => list.filter((item) => item.id !== id));
      texts.delete(id);
    },
    dropStashed: async (id) => {
      await command("dropStashed", id);
      stashed.update((list) => list.filter((item) => item.id !== id));
    },
    startSideChat: async (text) => {
      await command("startSideChat", text);
      return { server: target.server, thread: "docs" };
    },
    fork: async () => {
      await command("fork", null);
      return { server: target.server, thread: "docs" };
    },
  };
}

export function fixtureComposing(target: Target): FixtureComposing {
  const key = keyOf(target);
  let made = open.get(key);
  if (!made) open.set(key, (made = untracked(() => create(target))));
  return made;
}
