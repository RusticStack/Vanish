// Invented usage, limits and prices, for tests and pictures.
import { computed, signal, Storage, untracked } from "nsh";
import type {
  UsageByAccount, UsageByChat, UsageByModel, UsageByProvider, UsageFilter, UsageLimitAccount, UsageLimits, UsagePeriod, UsagePrice, UsagePriceProblem, UsageProvider,
  UsageReport, UsageServer, UsageTokens, UsageTotals,
} from "vanish-native";
import { client } from "../../shell/api";
import type { UsageData } from "./data";

export function invented(): UsageData {
  const MINUTE = 60_000;
  const HOUR = 60 * MINUTE;
  const DAY = 24 * HOUR;

  interface Sample {
    state?: "loading" | "failed" | "none" | "quiet";
    /** Accounts wait for the owner's word. */
    asks?: boolean;
    /** A server is still reading Codex. */
    partial?: boolean;
    /** Every change is refused with this text. */
    refuses?: string;
  }
  /** What a test asks for in the storage. */
  const sample = signal<Sample>({});
  void Storage.getItem("vanish.sample.usage").then((text) => text && sample.set(JSON.parse(text)));

  interface Model {
    provider: UsageProvider;
    model: string;
    /** Tokens of an ordinary day, in thousands. */
    daily: number;
    /** Dollars for a million tokens, all kinds mixed; none when nobody knows. */
    price: number | null;
    shift: number;
  }

  const models: readonly Model[] = [
    { provider: "claude", model: "claude-opus-5-6", daily: 31_000, price: 1.35, shift: 0 },
    { provider: "codex", model: "gpt-6-codex", daily: 42_000, price: 0.62, shift: 2 },
    { provider: "claude", model: "claude-sonnet-5-6", daily: 12_400, price: 0.81, shift: 4 },
    { provider: "antigravity", model: "gemini-4-pro", daily: 7_600, price: 0.74, shift: 1 },
    { provider: "claude", model: "claude-haiku-5-5", daily: 4_100, price: 0.22, shift: 3 },
    { provider: "codex", model: "gpt-6-mini", daily: 2_700, price: 0.12, shift: 5 },
    { provider: "antigravity", model: "orchard-preview", daily: 900, price: null, shift: 2 },
  ];
  const order: readonly UsageProvider[] = ["codex", "claude", "antigravity"];
  const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

  const allowed = signal<ReadonlySet<string>>(new Set());
  const resetsLeft = signal(2);
  const table = signal<readonly UsagePrice[]>([{ model: "gpt-6-mini", countsAs: "", input: "0.4", output: "1.6", cacheRead: "0.04", cacheWrite: "" }]);

  /** How busy a period was: weeks have weekends, days have nights. */
  function busy(at: number, shift: number, hourly: boolean): number {
    if (hourly) return Math.max(0, Math.sin(((at + shift) / 24) * Math.PI * 2 - 1.2)) * 0.12 + (at > 18 ? 0.04 : 0);
    const day = (at + shift) % 7;
    const wave = 0.75 + 0.45 * Math.sin(at / 3.1 + shift) + 0.2 * Math.sin(at / 1.3 + shift * 2);
    return day >= 5 ? wave * 0.25 : wave;
  }

  const parts = (all: number): UsageTokens => ({
    input: Math.round(all * 0.05), cacheRead: Math.round(all * 0.88), cacheWrite: Math.round(all * 0.045), output: Math.round(all * 0.025), thinking: Math.round(all * 0.011),
  });

  const sum = (values: readonly number[]) => values.reduce((total, value) => total + value, 0);

  function servers(filter: UsageFilter, status: string): UsageServer[] {
    const partial = sample().partial === true;
    return client().connections().map((connection, index) => {
      const reads = partial && index === 0 && !filter.limits;
      return { key: connection.server, name: connection.label, status: reads ? "Refreshing…" : status, tone: reads ? "busy" : status === "Ready" ? "ready" : status.endsWith("…") ? "busy" : "trouble" };
    });
  }

  /** The first server did most of the work. */
  function weight(filter: UsageFilter): number {
    const all = client().connections().map((connection) => connection.server);
    const share = (key: string) => (all.length === 1 ? 1 : key === all[0] ? 0.7 : 0.3 / (all.length - 1));
    return sum((filter.servers ?? all).filter((key) => all.includes(key)).map(share));
  }

  function periodsOf(filter: UsageFilter): Omit<UsagePeriod, "cost" | "tokens">[] {
    const now = Date.now();
    if (filter.days === 1) {
      return Array.from({ length: 24 }, (_, index) => {
        const at = new Date(now - (24 - index) * HOUR);
        const hour = at.getHours();
        const label = filter.hour12 ? `${((hour + 11) % 12) + 1} ${hour < 12 ? "AM" : "PM"}` : `${String(hour).padStart(2, "0")}:00`;
        return { key: `hour-${index}`, label, long: `${label} ${at.getDate() === new Date(now).getDate() ? "today" : "yesterday"}` };
      });
    }
    return Array.from({ length: filter.days }, (_, index) => {
      const at = new Date(now - (filter.days - 1 - index) * DAY);
      const label = `${months[at.getMonth()]} ${at.getDate()}`;
      return { key: `day-${index}`, label, long: label };
    });
  }

  function totals(rows: readonly UsageByModel[], sessions: number): UsageTotals {
    const cost = sum(rows.map((row) => row.cost ?? 0));
    const kind = (pick: (tokens: UsageTokens) => number) => sum(rows.map((row) => pick(row.tokens)));
    const all = { input: kind((t) => t.input), cacheRead: kind((t) => t.cacheRead), cacheWrite: kind((t) => t.cacheWrite), output: kind((t) => t.output), thinking: kind((t) => t.thinking) };
    const unpriced = rows.some((row) => row.cost === null);
    return {
      cost, tokens: all, sessions, records: sessions * 34, unpricedRecords: unpriced ? 212 : 0, saved: cost * 4.1, savings: rows.length === 0 ? "unavailable" : unpriced ? "partial" : "complete",
      costInput: cost * 0.17, costCacheRead: cost * 0.39, costCacheWrite: cost * 0.23, costOutput: cost * 0.21, costOther: 0,
      costStandard: cost * 0.86, costFast: cost * 0.14, costUltrafast: 0, premium: cost * 0.07,
    };
  }

  const nothing = (filter: UsageFilter, standing: UsageReport["standing"], status: string, notes: string[] = []): UsageReport => ({
    standing, servers: servers(filter, status), partial: standing === "loading", window: "", hourly: filter.days === 1, totals: totals([], 0),
    providers: [], models: [], accounts: [], chats: [], outsideCost: 0, outsideTokens: 0, periods: [], notes, access: [],
  });

  function report(filter: UsageFilter, only?: { provider: UsageProvider; model: string }): UsageReport {
    const { state, asks, partial } = sample();
    if (filter.limits) return nothing(filter, "shown", "Ready");
    if (state === "none") return nothing(filter, "none", "");
    if (state === "loading") return nothing(filter, "loading", "Scanning…");
    if (state === "failed") return nothing(filter, "failed", "Unavailable", ["The usage files could not be read."]);
    const share = weight(filter);
    if (share === 0) return nothing(filter, "unpicked", "Ready");
    const hourly = filter.days === 1;
    const used = models.filter((model) => state !== "quiet" && !filter.hidden.includes(model.provider) && (!only || (only.model === model.model && only.provider === model.provider)));
    const names = periodsOf(filter);
    const byModel = used.map((model) => names.map((_, index) => Math.round(model.daily * 1000 * share * busy(index, model.shift, hourly))));
    const rows = used.map((model, index): UsageByModel => {
      const all = sum(byModel[index]!);
      return { key: `${model.provider} ${model.model}`, provider: model.provider, model: model.model, cost: model.price === null ? null : (all / 1e6) * model.price, tokens: parts(all), unpricedTokens: model.price === null ? all : 0 };
    });
    const all = (tokens: UsageTokens) => tokens.input + tokens.cacheRead + tokens.cacheWrite + tokens.output;
    const active = order.filter((provider) => rows.some((row) => row.provider === provider && all(row.tokens) > 0));
    const providers = active.map((provider, index): UsageByProvider => {
      const own = rows.filter((row) => row.provider === provider);
      return { provider, cost: sum(own.map((row) => row.cost ?? 0)), tokens: sum(own.map((row) => all(row.tokens))), sessions: Math.round(filter.days * (9 - index * 3) * share) + 3, growing: partial === true && provider === "codex" };
    });
    const periods = names.map((name, at): UsagePeriod => {
      const of = (value: (model: Model, tokens: number) => number) =>
        active.map((provider) => sum(used.map((model, index) => (model.provider === provider ? value(model, byModel[index]![at]!) : 0))));
      return { ...name, tokens: of((_, tokens) => tokens), cost: of((model, tokens) => (tokens / 1e6) * (model.price ?? 0)) };
    });
    const accounts = providers.flatMap((row): UsageByAccount[] => {
      const account = (name: string, folder: string, part: number): UsageByAccount => ({
        key: folder, provider: row.provider, name, folder, server: client().connections().length > 1 && !filter.servers ? client().connections()[0]!.label : null,
        cost: row.cost * part, tokens: row.tokens * part,
      });
      if (row.provider === "codex") return [account("Codex", "C:\\Users\\sam\\.codex\\sessions", 1)];
      if (row.provider === "antigravity") return [account("Antigravity", "C:\\Users\\sam\\.antigravity", 1)];
      return [account("Claude Work", "C:\\Users\\sam\\.claude-work\\projects", 0.72), account("Night shift", "C:\\Users\\sam\\.claude\\projects", 0.28)];
    });
    const server = client().connections()[0]!;
    // The first chats are those of the list, the others fill the page.
    const chat = (thread: string, title: string, provider: UsageProvider, part: number): UsageByChat[] => {
      const own = providers.find((row) => row.provider === provider);
      return own ? [{ key: thread, server: server.server, serverName: null, thread, title, provider, cost: own.cost * part, tokens: own.tokens * part }] : [];
    };
    const chats = [
      ...chat("queue", "Refactor the event queue", "claude", 0.31),
      ...chat("flaky", "Fix the flaky upload test", "codex", 0.27),
      ...chat("docs", "Write the setup guide", "antigravity", 0.6),
      ...Array.from({ length: 58 }, (_, index) => chat(`old-${index}`, `Release ${58 - index} of the harbor service`, "claude", 0.1 / (index + 2))).flat(),
    ].sort((a, b) => (b.cost ?? 0) - (a.cost ?? 0));
    const inChats = (value: (row: UsageByChat) => number) => sum(chats.map(value));
    return {
      standing: "shown", servers: servers(filter, "Ready"), partial: partial === true, hourly,
      window: hourly ? `${names[0]!.long} to now` : `${names[0]!.label} to ${names.at(-1)!.label}`,
      totals: totals(rows, sum(providers.map((row) => row.sessions))),
      providers, periods,
      models: rows.filter((row) => all(row.tokens) > 0).sort((a, b) => (b.cost ?? 0) - (a.cost ?? 0)),
      accounts: accounts.sort((a, b) => b.cost - a.cost),
      chats,
      outsideCost: sum(providers.map((row) => row.cost)) - inChats((row) => row.cost ?? 0),
      outsideTokens: sum(providers.map((row) => row.tokens)) - inChats((row) => row.tokens),
      notes: partial ? ["2 malformed or inconsistent usage record(s) were skipped; usage may be incomplete."] : [],
      access: asks && !allowed().has("claude-home")
        ? [{ server: server.server, serverName: server.label, instance: "claude-home", provider: "claude", name: "Night shift", paths: ["C:\\Users\\sam\\.claude\\projects"] }]
        : [],
    };
  }

  function limits(filter: UsageFilter): UsageLimits {
    const { state } = sample();
    const now = Date.now();
    const empty = { servers: servers(filter, "Ready"), busy: false, accounts: [], notes: [] };
    if (!filter.limits) return { ...empty, standing: "shown" };
    if (state === "none") return { ...empty, standing: "none" };
    if (state === "loading") return { ...empty, standing: "loading", busy: true };
    if (state === "quiet") return { ...empty, standing: "shown" };
    if (state === "failed") return { ...empty, standing: "failed", notes: ["The server gave no answer."] };
    if (weight(filter) === 0) return { ...empty, standing: "unpicked" };
    const first = client().connections()[0]!;
    const account = (key: string, driver: string, name: string, more: Partial<UsageLimitAccount>): UsageLimitAccount => ({
      key, driver, name, plan: null, color: null, servers: [first.label], server: first.server, instance: key, checkedAt: now - 3 * MINUTE, windows: [],
      problem: null, needsAccess: false, resets: 0, resetsExpireAt: null, ...more,
    });
    return {
      ...empty,
      standing: "shown",
      accounts: [
        account("codex", "codex", "Codex", {
          plan: "Pro", resets: resetsLeft(), resetsExpireAt: now + 9 * DAY,
          windows: [
            { id: "primary", label: "5 hour limit", usedPercent: resetsLeft() < 2 ? 0 : 82, resetsAt: now + 95 * MINUTE, minutes: 300 },
            { id: "secondary", label: "Weekly limit", usedPercent: 41, resetsAt: now + 3 * DAY + 4 * HOUR, minutes: 7 * 24 * 60 },
          ],
        }),
        account("claude-work", "claudeAgent", "Claude Work", {
          plan: "Max", color: "#d97757", servers: client().connections().map((connection) => connection.label),
          windows: [
            { id: "five_hour", label: "Session", usedPercent: 94, resetsAt: now + 41 * MINUTE, minutes: 300 },
            { id: "seven_day", label: "Weekly, all models", usedPercent: 48, resetsAt: now + 2 * DAY + 7 * HOUR, minutes: 7 * 24 * 60 },
            { id: "seven_day_opus", label: "Weekly, Opus", usedPercent: 12, resetsAt: now + 2 * DAY + 7 * HOUR, minutes: 7 * 24 * 60 },
          ],
        }),
        account("claude-home", "claudeAgent", "Night shift", {
          plan: "Pro", problem: "Could not read limits.",
        }),
      ],
      notes: [],
    };
  }

  const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));
  async function change(apply: () => void) {
    await wait(60);
    const refuses = untracked(sample).refuses;
    if (refuses) throw new Error(refuses);
    apply();
  }

  return {
    open(first) {
      const filter = signal(first);
      return {
        report: computed(() => report(filter())),
        limits: computed(() => limits(filter())),
        show: (next) => filter.set(next),
        refresh() {},
        model: (provider, model) => report(filter(), { provider, model }),
      };
    },
    allow: (_server, instance) => change(() => allowed.update((known) => new Set([...known, instance]))),
    async useReset() {
      await change(() => resetsLeft.update((left) => left - 1));
      return "Reset applied. Your windows have cleared.";
    },
    prices: () => table(),
    // The rules are Rust's; some of them are enough to see how a problem looks.
    priceProblems: (rows) =>
      rows.flatMap((row, index): UsagePriceProblem[] => {
        const typed = Object.values(row).some((text: string) => text.trim() !== "");
        if (typed && !row.model.trim()) return [{ row: index, text: "Enter a model ID.", unfinished: true }];
        if (typed && [row.input, row.output].some((text) => text.trim() !== "" && !(Number(text) >= 0))) return [{ row: index, text: "Use non-negative numbers for prices.", unfinished: false }];
        return typed && !row.countsAs && !row.input ? [{ row: index, text: "Input is required.", unfinished: true }] : [];
      }),
    savePrices: (_server, _before, after) => change(() => table.set(after.filter((row) => row.model.trim() !== ""))),
  };
}
