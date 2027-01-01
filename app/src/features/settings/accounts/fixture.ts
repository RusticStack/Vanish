// Invented accounts, for tests and pictures. Nothing here reads the computer. Sign-ins and
// downloads run on short timers.
import { signal, untracked, type Signal } from "nsh";
import type { Provider } from "../../../shell/api";
import type {
  Account, AccountModel, AccountsData, AccountsState, AuthInteraction, AuthMethod, AuthState, InstallState, UsageLimits, UsageWindow,
} from "./data";

export type AccountsScenario = "content" | "failed" | "fresh";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const STEP = 60;
const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

const model = (slug: string, name: string, rest: Partial<AccountModel> = {}): AccountModel => ({
  slug, name, isCustom: false, hidden: false, favorite: false, optionsFrom: null, notes: [], ...rest,
});

const claudeModels = [
  model("claude-opus-5-5", "Claude Opus 5.5", { favorite: true, notes: ["Fast mode"] }),
  model("claude-fable-5-1", "Claude Fable 5.1"),
  model("claude-sonnet-5", "Claude Sonnet 5"),
  model("claude-haiku-5", "Claude Haiku 5", { notes: ["No reasoning"] }),
  model("claude-opus-4-8", "Claude Opus 4.8", { hidden: true }),
];
const codexModels = [
  model("gpt-6.1-codex", "GPT-6.1 Codex", { notes: ["Fast mode"] }),
  model("gpt-6.1-codex-mini", "GPT-6.1 Codex Mini"),
  model("gpt-6", "GPT-6", { notes: ["Fast mode"] }),
];
const antigravityModels = Array.from({ length: 11 }, (_, index) =>
  model(`gemini-3.${index}-pro`, `Gemini 3.${index} Pro`, { hidden: index < 6 }));

const windows = (now: number, session: number, weekly: number, extra: UsageWindow[] = []): UsageLimits => ({
  windows: [
    { id: "session", label: "Session", usedPercent: session, resetsAt: now + 2 * HOUR + 14.5 * MINUTE },
    { id: "weekly", label: "Weekly", usedPercent: weekly, resetsAt: now + 3 * 24 * HOUR + 5.5 * HOUR },
    ...extra,
  ],
  needsUsageAccess: false,
  unavailable: null,
});

const account = (id: string, provider: Provider, name: string, rest: Partial<Account> = {}): Account => ({
  id, provider, name,
  color: null,
  enabled: true,
  offIn: [],
  defaultModel: null,
  builtIn: false,
  changed: false,
  installed: true,
  canInstall: true,
  version: { claude: "2.4.19", codex: "0.161.0", antigravity: "2026-12-02", devin: "3000.18.13", grok: "2.0.31" }[provider],
  status: "ready",
  auth: { status: "authenticated", email: null, label: null },
  message: null,
  usageAccess: true,
  models: { claude: claudeModels, codex: codexModels, antigravity: antigravityModels, devin: [], grok: [model("grok-build", "Grok Build")] }[provider],
  environment: [],
  config: {},
  limits: null,
  update: null,
  ...rest,
});

const signedOut = { status: "unauthenticated", email: null, label: null } as const;

function invented(now: number): Account[] {
  return [
    account("codex", "codex", "Codex", {
      builtIn: true,
      auth: { status: "authenticated", email: "ada@harbor.example", label: "ChatGPT Pro" },
      limits: windows(now, 41, 18),
      update: { latestVersion: "0.163.0", canUpdate: true, command: "npm install -g @openai/codex@latest", required: false, phase: "idle", message: null },
    }),
    account("claudeAgent", "claude", "Claude", {
      builtIn: true, defaultModel: "Claude Opus 5.5",
      auth: { status: "authenticated", email: "ada@harbor.example", label: "Claude Max" },
      limits: windows(now, 63, 34, [{ id: "weekly-opus", label: "Opus", usedPercent: 92, resetsAt: now + 26 * HOUR + 0.5 * MINUTE }]),
      environment: [
        { name: "HTTPS_PROXY", value: "http://proxy.harbor.example:3128", sensitive: false },
        { name: "ANTHROPIC_AUTH_TOKEN", value: "", sensitive: true },
      ],
    }),
    account("claude_work", "claude", "Claude Work", {
      color: "#22c55e",
      auth: { status: "authenticated", email: "lovelace@lantern.example", label: "Claude Team" },
      limits: windows(now, 7, 71),
      config: { homePath: "~/.claude-accounts/work" },
    }),
    account("claude_studio", "claude", "Studio", {
      color: "#a855f7", status: "error", auth: signedOut, limits: null, models: [],
      message: "This account is signed out. Sign in to use it.",
      config: { homePath: "~/.claude-accounts/studio" },
    }),
    account("devin", "devin", "Devin", {
      builtIn: true, auth: signedOut, status: "warning", message: "Run devin auth login in a terminal on this computer, then refresh Devin.",
    }),
    account("grok", "grok", "Grok Build", {
      builtIn: true, auth: { status: "unknown", email: null, label: null },
    }),
    account("antigravity", "antigravity", "Antigravity", {
      builtIn: true, enabled: false,
      auth: { status: "authenticated", email: "ada@harbor.example", label: "Google AI Pro" },
      limits: { windows: [], needsUsageAccess: false, unavailable: { reason: "unsupported", message: null } },
    }),
  ];
}

const bare = (item: Account): Account => ({
  ...item, installed: false, version: null, enabled: item.provider === "codex" || item.provider === "claude", status: "warning", auth: { status: "unknown", email: null, label: null },
  models: [], environment: [], limits: null, update: null, message: null, defaultModel: null,
});

const quiet: InstallState = { phase: "idle", operation: null, message: null };

const authMethods: Record<Provider, readonly AuthMethod[]> = {
  claude: [
    { id: "claudeai", name: "Claude subscription", description: null },
    { id: "console", name: "Anthropic Console", description: "Paid by use." },
  ],
  codex: [
    { id: "chatgpt", name: "ChatGPT", description: null },
    { id: "device", name: "ChatGPT with a code", description: "For a computer without a browser." },
    { id: "api-key", name: "API key", description: "Paid by use." },
  ],
  antigravity: [],
  devin: [],
  grok: [],
};

function interaction(provider: Provider, method: string | null): AuthInteraction {
  if (method === "device") return { type: "deviceCode", id: "code", url: "https://auth.openai.com/codex/device", userCode: "KX4F-92QD" };
  if (method === "api-key") return { type: "credentials", id: "key", url: null, fields: [{ name: "apiKey", label: "API key", secret: true }] };
  if (provider === "claude") return { type: "browser", id: "link", url: "https://claude.ai/oauth/authorize?client_id=example&state=example", takesCode: true };
  if (provider === "codex") return { type: "browser", id: "link", url: "https://auth.openai.com/oauth/authorize?state=example", takesCode: false };
  return { type: "credentials", id: "code", url: "https://accounts.google.com/o/oauth2/v2/auth?state=example", fields: [{ name: "code", label: "Code from the Antigravity page", secret: false }] };
}

const refuse = (message: string) => Promise.reject(new Error(message));

export function fixtureAccounts(scenario: AccountsScenario = "content"): AccountsData {
  const now = Date.now();
  const all = invented(now);
  const first = all.filter((item) => item.builtIn);
  const list = signal<readonly Account[]>(
    scenario === "failed" ? [] : scenario === "fresh" ? first.map(bare) : all,
  );
  const state = signal<AccountsState>({
    phase: scenario === "failed" ? "failed" : "ready",
    message: scenario === "failed" ? "The server did not answer." : null,
    checkedAt: scenario === "failed" ? null : now - MINUTE,
    checking: false,
  });
  const auth = new Map<string, Signal<AuthState>>();
  const authOf = (id: string) => {
    let found = auth.get(id);
    if (!found) auth.set(id, (found = signal<AuthState>({ phase: "idle", flow: null, message: null, methods: authMethods[find(id).provider], interaction: null })));
    return found;
  };
  const step = (id: string, phase: AuthState["phase"], rest: Partial<AuthState> = {}) =>
    authOf(id).update((value) => ({ ...value, phase, flow: "flow", message: null, interaction: null, ...rest }));
  const programs = new Map<Provider, Signal<InstallState>>();
  const program = (id: string) => {
    const { provider } = find(id);
    let found = programs.get(provider);
    if (!found) programs.set(provider, (found = signal(quiet)));
    return found;
  };
  const find = (id: string) => untracked(list).find((item) => item.id === id)!;
  const patch = (id: string, change: Partial<Account>) => list.update((items) => items.map((item) => (item.id === id ? { ...item, ...change } : item)));
  const patchProvider = (provider: Provider, change: (item: Account) => Partial<Account>) =>
    list.update((items) => items.map((item) => (item.provider === provider ? { ...item, ...change(item) } : item)));
  let serial = 0;

  const finish = (id: string) => {
    const item = find(id);
    const known = all.find((candidate) => candidate.provider === item.provider)!;
    step(id, "succeeded", { message: "Signed in." });
    patch(id, {
      status: "ready", message: null, models: known.models, limits: known.limits,
      auth: { status: "authenticated", email: "grace@orchard.example", label: known.auth.label },
    });
  };

  return {
    state: () => state(),
    accounts: () => list(),
    signIn: (_server, id) => untracked(() => authOf(id)),
    install: (_server, id) => untracked(() => program(id)),

    refresh: async () => {
      state.update((value) => ({ ...value, checking: true }));
      await wait(4 * STEP);
      const wasDown = untracked(state).phase !== "ready";
      if (wasDown) list.set(all);
      state.set({ phase: "ready", message: null, checkedAt: Date.now(), checking: false });
    },
    add: async (_server, item) => {
      await wait(STEP);
      if (item.name === "Refused") return refuse("The settings file cannot be written. Check that the disk is not full, then try again.");
      const id = `${item.provider}_${++serial}`;
      list.update((items) => {
        const made = account(id, item.provider, item.name, { color: item.color, status: "error", auth: signedOut, models: [], limits: null, config: {} });
        const last = items.findLastIndex((other) => other.provider === item.provider);
        return [...items.slice(0, last + 1), made, ...items.slice(last + 1)];
      });
      return id;
    },
    change: async (_server, id, change) => {
      patch(id, { ...change, changed: true });
    },
    changeModels: async (_server, id, change) => {
      const models = [...find(id).models];
      const at = "slug" in change ? models.findIndex((item) => item.slug === change.slug) : -1;
      switch (change.type) {
        case "hide":
          patch(id, { models: models.map((item) => (change.slugs.includes(item.slug) ? { ...item, hidden: change.hidden } : item)) });
          break;
        case "favorite":
          models[at] = { ...models[at]!, favorite: change.favorite };
          patch(id, { models });
          break;
        case "move": {
          const same = (item: AccountModel) => item.favorite === models[at]!.favorite && (item.favorite || item.hidden === models[at]!.hidden);
          let to = at + change.by;
          while (models[to] && !same(models[to]!)) to += change.by;
          if (models[to]) [models[at], models[to]] = [models[to]!, models[at]!];
          patch(id, { models });
          break;
        }
        case "add":
          await wait(STEP);
          patch(id, { models: [...models, model(change.slug, change.slug, { isCustom: true })] });
          break;
        case "edit":
          models[at] = { ...models[at]!, name: change.name, optionsFrom: change.optionsFrom };
          patch(id, { models });
          break;
        case "remove":
          patch(id, { models: models.filter((item) => item.slug !== change.slug) });
      }
    },
    useInProject: async (_server, id, project, used) => {
      const others = find(id).offIn.filter((item) => item !== project);
      patch(id, { offIn: used ? others : [...others, project] });
    },
    setDefault: async (_server, id) => {
      const next = id === null ? undefined : find(id);
      const before = untracked(list).find((item) => item.defaultModel !== null);
      const shown = next?.models.filter((item) => !item.hidden) ?? [];
      const kept = before?.provider === next?.provider ? before?.defaultModel : null;
      const model = kept ?? (shown.find((item) => item.favorite) ?? shown[0])?.name ?? null;
      if (next && !model) return refuse("This account has no model yet. Sign in first.");
      list.update((items) => items.map((item) => ({ ...item, defaultModel: item.id === id ? model : null })));
    },
    reset: async (_server, id) => {
      // The sign-in is the vendor's and stays.
      const { provider } = find(id);
      patch(id, { name: { claude: "Claude", codex: "Codex", antigravity: "Antigravity", devin: "Devin", grok: "Grok Build" }[provider], color: null, enabled: provider === "codex" || provider === "claude", changed: false, config: {}, environment: [] });
    },
    remove: async (_server, id) => {
      list.update((items) => items.filter((item) => item.id !== id));
    },

    startSignIn: async (_server, id, method) => {
      step(id, "starting");
      await wait(2 * STEP);
      if (untracked(authOf(id)).phase !== "starting") return;
      const asked = interaction(find(id).provider, method);
      step(id, "waiting", { interaction: asked });
      if (asked.type !== "browser" || asked.takesCode) return;
      // The program hears from the browser itself.
      await wait(12 * STEP);
      if (untracked(authOf(id)).interaction === asked) finish(id);
    },
    finishSignIn: async (_server, id, _flow, pasted) => {
      step(id, "verifying");
      await wait(3 * STEP);
      if (pasted === "wrong") step(id, "failed", { message: "The code was not accepted. Start the sign-in again to get a new one." });
      else finish(id);
    },
    answerSignIn: async (_server, id) => {
      step(id, "verifying");
      await wait(3 * STEP);
      finish(id);
    },
    cancelSignIn: async (_server, id) => step(id, "cancelled"),
    signOut: async (_server, id) => {
      await wait(STEP);
      step(id, "idle", { flow: null });
      patch(id, { status: "error", auth: signedOut, models: [], limits: null, message: null });
    },

    startInstall: async (_server, id) => {
      const state = program(id);
      const { provider } = find(id);
      for (let part = 0; part <= 4; part++) {
        if (part > 0 && untracked(state).phase === "idle") return;
        state.set({ ...quiet, phase: "downloading", operation: "install" });
        await wait(2 * STEP);
      }
      if (untracked(state).phase === "idle") return;
      state.set({ ...quiet, phase: "verifying", operation: "install" });
      await wait(STEP);
      state.set(quiet);
      patchProvider(provider, () => ({ installed: true, version: { claude: "2.4.19", codex: "0.163.0", antigravity: "2026-12-02", devin: "3000.18.13", grok: "2.0.31" }[provider], status: "error", auth: signedOut, message: null }));
    },
    cancelInstall: async (_server, id) => program(id).set(quiet),
    updateProgram: async (_server, id) => {
      const { provider } = find(id);
      patchProvider(provider, (item) => ({ update: item.update && { ...item.update, phase: "running", message: null } }));
      await wait(4 * STEP);
      patchProvider(provider, (item) => ({ version: item.update?.latestVersion ?? item.version, update: null }));
    },
  };
}
