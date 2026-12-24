// Invented accounts, for tests and pictures and until the server's answers are wired in. Nothing
// here reads the computer. Sign-ins and downloads run on short timers.
import { signal, untracked, type Signal } from "nsh";
import type { Provider } from "../../../shell/api";
import type {
  Account, AccountModel, AccountsData, AccountsState, AuthInteraction, AuthMethod, AuthState, InstallState, ProviderPreferences, UsageLimits, UsageWindow,
} from "./data";

export type AccountsScenario = "content" | "loading" | "failed" | "fresh" | "installed";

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
  checkedAt: now - 2 * MINUTE,
  windows: [
    { id: "session", kind: "session", label: "Session", usedPercent: session, resetsAt: now + 2 * HOUR + 14.5 * MINUTE },
    { id: "weekly", kind: "weekly", label: "Weekly", usedPercent: weekly, resetsAt: now + 3 * 24 * HOUR + 5.5 * HOUR },
    ...extra,
  ],
  needsUsageAccess: false,
  unavailable: null,
});

const account = (id: string, provider: Provider, name: string, rest: Partial<Account> = {}): Account => ({
  id, provider, name,
  color: null,
  enabled: true,
  defaultModel: null,
  builtIn: false,
  changed: false,
  installed: true,
  version: { claude: "2.4.19", codex: "0.161.0", antigravity: "2026-12-02" }[provider],
  status: "ready",
  auth: { status: "authenticated", email: null, label: null },
  message: null,
  usageAccess: true,
  models: { claude: claudeModels, codex: codexModels, antigravity: antigravityModels }[provider],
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
      limits: windows(now, 63, 34, [{ id: "weekly-opus", kind: "weekly", label: "Opus", usedPercent: 92, resetsAt: now + 26 * HOUR + 0.5 * MINUTE }]),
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
    account("antigravity", "antigravity", "Antigravity", {
      builtIn: true, enabled: false,
      auth: { status: "authenticated", email: "ada@harbor.example", label: "Google AI Pro" },
      limits: { checkedAt: now, windows: [], needsUsageAccess: false, unavailable: { reason: "unsupported", message: null } },
    }),
  ];
}

const bare = (installed: boolean) => (item: Account): Account => ({
  ...item, installed, version: installed ? item.version : null, enabled: item.provider !== "antigravity", status: installed ? "error" : "warning", auth: installed ? signedOut : { status: "unknown", email: null, label: null },
  models: [], environment: [], limits: null, update: null, message: null, defaultModel: null,
});

const idle: AuthState = { phase: "idle", message: null, interaction: null };
const documentation: Record<Provider, string> = {
  claude: "https://code.claude.com/docs/en/setup",
  codex: "https://developers.openai.com/codex/cli",
  antigravity: "https://antigravity.google/docs",
};
const installed = (provider: Provider): InstallState => ({
  phase: "installed", downloadedBytes: 0, totalBytes: null, message: null, canRemove: provider === "antigravity", documentationUrl: documentation[provider],
});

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
};

function interaction(provider: Provider, method: string | null): AuthInteraction {
  if (method === "device") return { type: "deviceCode", id: "code", url: "https://auth.openai.com/codex/device", userCode: "KX4F-92QD" };
  if (method === "api-key") return { type: "credentials", id: "key", fields: [{ name: "apiKey", label: "API key", secret: true }] };
  if (provider === "claude") return { type: "browser", id: "link", url: "https://claude.ai/oauth/authorize?client_id=example&state=example", accepts: "code" };
  if (provider === "codex") return { type: "browser", id: "link", url: "https://auth.openai.com/oauth/authorize?state=example", accepts: "url" };
  return { type: "browser", id: "link", url: "https://accounts.google.com/o/oauth2/v2/auth?state=example", accepts: null };
}

/** Some commands refuse, as a server would. */
const refuse = (message: string) => Promise.reject(new Error(message));

export function fixtureAccounts(scenario: AccountsScenario = "content"): AccountsData {
  const now = Date.now();
  const all = invented(now);
  const first = all.filter((item) => item.builtIn);
  const list = signal<readonly Account[]>(
    scenario === "loading" || scenario === "failed" ? [] : scenario === "fresh" ? first.map(bare(false)) : scenario === "installed" ? first.map(bare(true)) : all,
  );
  const state = signal<AccountsState>({
    phase: scenario === "loading" ? "loading" : scenario === "failed" ? "failed" : "ready",
    message: scenario === "failed" ? "The server did not answer." : null,
    checkedAt: scenario === "loading" || scenario === "failed" ? null : now - MINUTE,
    checking: false,
  });
  const preferences = signal<ProviderPreferences>({ autoUpdate: false, checkMinutes: 5, idleCompaction: "onReturn" });
  const auth = new Map<string, Signal<AuthState>>();
  const authOf = (id: string) => {
    let found = auth.get(id);
    if (!found) auth.set(id, (found = signal(idle)));
    return found;
  };
  const programs = new Map<Provider, Signal<InstallState>>();
  const program = (provider: Provider) => {
    let found = programs.get(provider);
    if (!found) programs.set(provider, (found = signal<InstallState>(scenario === "fresh" ? { ...installed(provider), phase: "missing", canRemove: false } : installed(provider))));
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
    authOf(id).set({ phase: "succeeded", message: "Signed in.", interaction: null });
    patch(id, {
      status: "ready", message: null, models: known.models, limits: known.limits,
      auth: { status: "authenticated", email: "grace@orchard.example", label: known.auth.label },
    });
  };

  return {
    state: () => state(),
    accounts: () => list(),
    preferences: () => preferences(),
    auth: (_server, id) => authOf(id)(),
    methods: (_server, id) => authMethods[find(id).provider],
    install: (_server, provider) => program(provider)(),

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
      patch(id, { name: { claude: "Claude", codex: "Codex", antigravity: "Antigravity" }[find(id).provider], color: null, enabled: false, changed: false, config: {}, environment: [] });
    },
    remove: async (_server, id) => {
      list.update((items) => items.filter((item) => item.id !== id));
    },
    changePreferences: async (_server, change) => preferences.update((value) => ({ ...value, ...change })),

    startSignIn: async (_server, id, method) => {
      authOf(id).set({ phase: "starting", message: null, interaction: null });
      await wait(2 * STEP);
      if (untracked(authOf(id)).phase !== "starting") return;
      authOf(id).set({ phase: "waiting", message: null, interaction: interaction(find(id).provider, method) });
    },
    answerSignIn: async (_server, id, _interaction, values) => {
      const text = Object.values(values).join("");
      authOf(id).set({ phase: "verifying", message: null, interaction: null });
      await wait(3 * STEP);
      if (text === "wrong") authOf(id).set({ phase: "failed", message: "The code was not accepted. Start the sign-in again to get a new one.", interaction: null });
      else finish(id);
    },
    cancelSignIn: async (_server, id) => authOf(id).set({ phase: "cancelled", message: null, interaction: null }),
    signOut: async (_server, id) => {
      await wait(STEP);
      authOf(id).set(idle);
      patch(id, { status: "error", auth: signedOut, models: [], limits: null, message: null });
    },

    startInstall: async (_server, provider) => {
      const state = program(provider);
      const total = { claude: 212_000_000, codex: 96_000_000, antigravity: 340_000_000 }[provider];
      const set = (change: Partial<InstallState>) => state.update((value) => ({ ...value, ...change }));
      set({ phase: "resolving", message: null, downloadedBytes: 0, totalBytes: total });
      await wait(STEP);
      for (let part = 1; part <= 4; part++) {
        if (untracked(state).phase === "missing") return;
        set({ phase: "downloading", downloadedBytes: (total * part) / 4 });
        await wait(2 * STEP);
      }
      for (const phase of ["extracting", "verifying"] as const) {
        if (untracked(state).phase === "missing") return;
        set({ phase });
        await wait(STEP);
      }
      set({ phase: "installed", canRemove: true });
      patchProvider(provider, () => ({ installed: true, version: { claude: "2.4.19", codex: "0.163.0", antigravity: "2026-12-02" }[provider], status: "error", auth: signedOut, message: null }));
    },
    cancelInstall: async (_server, provider) => program(provider).update((value) => ({ ...value, phase: "missing", downloadedBytes: 0 })),
    removeProgram: async (_server, provider) => {
      program(provider).update((value) => ({ ...value, phase: "missing", canRemove: false }));
      patchProvider(provider, () => ({ installed: false, version: null, status: "warning", update: null }));
    },
    updateProgram: async (_server, provider) => {
      const step = (phase: "running" | "failed", message: string | null) => patchProvider(provider, (item) => ({ update: item.update && { ...item.update, phase, message } }));
      step("running", null);
      await wait(4 * STEP);
      patchProvider(provider, (item) => ({ version: item.update?.latestVersion ?? item.version, update: null }));
    },
  };
}
