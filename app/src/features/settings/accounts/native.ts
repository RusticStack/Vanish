// The accounts as Rust keeps them, in the shapes of data.ts.
import { cleanup, computed, signal, untracked } from "nsh";
import { Accounts, ProgramInstall, SignIn, type Account as NativeAccount, type AccountLimits, type SignInInteraction } from "vanish-native";
import type { Provider } from "../../../shell/api";
import { liveValue } from "../../../shell/live";
import { providerLabels } from "../../../ui";
import type { Account, AccountsData, AccountsState, AuthInteraction, UsageLimits } from "./data";

function limits(value: AccountLimits): UsageLimits {
  return {
    checkedAt: value.checkedAt,
    windows: value.windows.map((window) => ({ ...window, resetsAt: window.resetsAt ?? null })),
    needsUsageAccess: value.needsUsageAccess,
    unavailable: value.unavailable ? { reason: value.unavailable, message: value.message ?? null } : null,
  };
}

function account(value: NativeAccount): Account {
  const provider: Provider = value.provider;
  return {
    id: value.id,
    provider,
    name: value.name ?? providerLabels[provider],
    color: value.color ?? null,
    enabled: value.enabled,
    offIn: value.offIn,
    defaultModel: value.defaultModel ?? null,
    builtIn: value.builtIn,
    changed: value.changed,
    installed: value.installed,
    canInstall: value.canInstall,
    version: value.version ?? null,
    status: value.status,
    auth: { status: value.auth, email: value.email ?? null, label: value.plan ?? null },
    message: value.message ?? null,
    usageAccess: value.usageAccess,
    models: value.models.map((model) => ({ ...model, optionsFrom: model.optionsFrom ?? null })),
    environment: value.environment,
    config: Object.fromEntries(value.settings.map((setting) => [setting.key, setting.value])),
    limits: value.limits ? limits(value.limits) : null,
    update: value.update
      ? { ...value.update, latestVersion: value.update.latestVersion ?? null, command: value.update.command ?? null, message: value.update.message ?? null }
      : null,
  };
}

function interaction(value: SignInInteraction): AuthInteraction {
  switch (value.step) {
    case "browser":
      return { type: "browser", id: value.id, url: value.url, accepts: value.accepts ?? null };
    case "deviceCode":
      return { type: "deviceCode", id: value.id, url: value.url, userCode: value.code };
    case "credentials":
      return { type: "credentials", id: value.id, fields: value.fields };
  }
}

const loading: AccountsState = { phase: "loading", message: null, checkedAt: null, checking: false };
const pairs = (values: Readonly<Record<string, string>>) => Object.entries(values).map(([key, value]) => ({ key, value }));

export function nativeAccounts(): AccountsData {
  const all = liveValue(Accounts);
  const checking = signal<readonly string[]>([]);
  const servers = computed(() => new Map(all().map((server) => [server.server, { ...server, accounts: server.accounts.map(account) }])));
  return {
    state: (server) => {
      const found = servers().get(server);
      if (!found) return loading;
      return {
        phase: found.loaded ? "ready" : found.failure ? "failed" : "loading",
        message: found.failure ?? null,
        checkedAt: found.checkedAt ?? null,
        checking: checking().includes(server),
      };
    },
    accounts: (server) => servers().get(server)?.accounts ?? [],
    signIn: (server, id) => {
      const source = new SignIn(server, id);
      cleanup(() => source.dispose());
      const state = liveValue({ now: () => source.now(), onChange: (listener) => source.onChange(listener) });
      return computed(() => {
        const now = state();
        return {
          phase: now.phase,
          flow: now.flow ?? null,
          message: now.message ?? null,
          methods: now.methods.map((method) => ({ ...method, description: method.description ?? null })),
          interaction: now.interaction ? interaction(now.interaction) : null,
        };
      });
    },
    install: (server, id) => {
      const source = new ProgramInstall(server, id);
      cleanup(() => source.dispose());
      const state = liveValue({ now: () => source.now(), onChange: (listener) => source.onChange(listener) });
      return computed(() => {
        const now = state();
        return { ...now, operation: now.operation ?? null, totalBytes: now.totalBytes ?? null, message: now.message ?? null };
      });
    },

    refresh: async (server) => {
      if (untracked(checking).includes(server)) return;
      checking.update((list) => [...list, server]);
      try {
        await Accounts.refresh(server);
      } finally {
        checking.update((list) => list.filter((item) => item !== server));
      }
    },
    add: (server, { provider, name, color }) => Accounts.add(server, provider, name, color),
    change: (server, id, { config, color, environment, ...change }) =>
      Accounts.change(server, id, {
        ...change,
        ...(color === undefined ? {} : { color: color ?? "" }),
        ...(environment ? { environment: [...environment] } : {}),
        ...(config ? { settings: pairs(config) } : {}),
      }),
    changeModels: (server, id, change) => {
      switch (change.type) {
        case "hide":
          return Accounts.hideModels(server, id, [...change.slugs], change.hidden);
        case "favorite":
          return Accounts.setFavorite(server, id, change.slug, change.favorite);
        case "move":
          return Accounts.moveModel(server, id, change.slug, change.by > 0);
        case "add":
          return Accounts.addModel(server, id, change.slug);
        case "edit":
          return Accounts.editModel(server, id, change.slug, change.name, change.optionsFrom);
        case "remove":
          return Accounts.removeModel(server, id, change.slug);
      }
    },
    useInProject: (server, id, project, used) => Accounts.useInProject(server, id, project, used),
    setDefault: (server, id) => Accounts.setDefault(server, id),
    reset: (server, id) => Accounts.remove(server, id),
    remove: (server, id) => Accounts.remove(server, id),

    startSignIn: (server, id, method) => Accounts.startSignIn(server, id, method),
    finishSignIn: (server, id, flow, pasted) => Accounts.finishSignIn(server, id, flow, pasted),
    answerSignIn: (server, id, flow, step, values) => Accounts.answerSignIn(server, id, flow, step, pairs(values)),
    cancelSignIn: (server, id, flow) => Accounts.cancelSignIn(server, id, flow),
    signOut: (server, id) => Accounts.signOut(server, id),

    startInstall: (server, id) => Accounts.install(server, id),
    cancelInstall: (server, id, operation) => Accounts.cancelInstall(server, id, operation),
    updateProgram: (server, id) => Accounts.update(server, id),
  };
}
