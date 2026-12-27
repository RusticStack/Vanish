// Stand-in for the Usage part of the Rust module; its types are those of
// ext/vanish-native/src/usage/shown.rs. The screens show their own invented data.

export type UsageProvider = "codex" | "claude" | "antigravity";
export type UsageStanding = "none" | "unpicked" | "loading" | "failed" | "shown";
type UsageServerTone = "ready" | "busy" | "trouble";
type UsageSavings = "unavailable" | "partial" | "complete";

export interface UsageFilter { days: number; servers?: string[] | null; hidden: UsageProvider[]; hour12: boolean; limits: boolean }
export interface UsageServer { key: string; name: string; status: string; tone: UsageServerTone }
export interface UsageTokens { input: number; cacheRead: number; cacheWrite: number; output: number; thinking: number }
export interface UsageTotals {
  cost: number; tokens: UsageTokens; sessions: number; records: number; unpricedRecords: number; saved: number; savings: UsageSavings;
  costInput: number; costCacheRead: number; costCacheWrite: number; costOutput: number; costOther: number;
  costStandard: number; costFast: number; costUltrafast: number; premium: number;
}
export interface UsageByProvider { provider: UsageProvider; cost: number; tokens: number; sessions: number; growing: boolean }
export interface UsageByModel { key: string; provider: UsageProvider; model: string; cost?: number | null; tokens: UsageTokens; unpricedTokens: number }
export interface UsageByAccount { key: string; provider: UsageProvider; name: string; folder: string; server?: string | null; cost: number; tokens: number }
export interface UsageByChat { key: string; server: string; serverName?: string | null; thread: string; title: string; provider: UsageProvider; cost?: number | null; tokens: number }
export interface UsagePeriod { key: string; label: string; long: string; cost: number[]; tokens: number[] }
export interface UsageAccess { server: string; serverName: string; instance: string; provider: UsageProvider; name: string; paths: string[] }
export interface UsageReport {
  standing: UsageStanding; servers: UsageServer[]; partial: boolean; window: string; hourly: boolean; totals: UsageTotals;
  providers: UsageByProvider[]; models: UsageByModel[]; accounts: UsageByAccount[]; chats?: UsageByChat[] | null; outsideCost: number; outsideTokens: number; periods: UsagePeriod[]; notes: string[]; access: UsageAccess[];
}
export interface UsageLimitWindow { id: string; label: string; usedPercent: number; resetsAt?: number | null; minutes?: number | null }
export interface UsageLimitAccount {
  key: string; driver: string; name: string; plan?: string | null; color?: string | null; servers: string[]; server: string; instance: string;
  checkedAt: number; windows: UsageLimitWindow[]; problem?: string | null; needsAccess: boolean; resets: number; resetsExpireAt?: number | null;
}
export interface UsageLimits { standing: UsageStanding; servers: UsageServer[]; busy: boolean; accounts: UsageLimitAccount[]; notes: string[] }
export interface ThreadUsed { models: UsageByModel[]; cost?: number | null; tokens: UsageTokens; partlyPriced: boolean; needsAccess: boolean }
export interface UsagePrice { model: string; countsAs: string; input: string; output: string; cacheRead: string; cacheWrite: string }
export interface UsagePriceProblem { row: number; text: string; unfinished: boolean }

const real = (): never => {
  throw new Error("only in the app built with Rust");
};
const none = () => () => {};

export class UsageView {
  constructor(_filter: UsageFilter) {}
  show(_filter: UsageFilter): void {}
  refresh(): void {}
  dispose(): void {}
  now(): UsageReport { return real(); }
  onChange(_listener: (report: UsageReport) => void): () => void { return none(); }
  limits(): UsageLimits { return real(); }
  onLimits(_listener: (limits: UsageLimits) => void): () => void { return none(); }
  model(_provider: UsageProvider, _model: string): UsageReport { return real(); }
}

export class ThreadUsage {
  constructor(_server: string, _thread: string) {}
  dispose(): void {}
  now(): ThreadUsed { return real(); }
  onChange(_listener: (used: ThreadUsed) => void): () => void { return none(); }
}

type Tone = "warning" | "error";
export interface LimitRingHalf { left: number; tone?: Tone | null; resetsAt?: number | null }
export interface LimitRing { provider: UsageProvider; account?: string | null; short?: LimitRingHalf | null; week?: LimitRingHalf | null }
export class LimitRings {
  constructor() {}
  dispose(): void {}
  now(): LimitRing[] { return real(); }
  onChange(_listener: (rings: LimitRing[]) => void): () => void { return none(); }
}

interface UsageModule {
  allow(server: string, instance: string, allowed: boolean): Promise<void>;
  useReset(server: string, instance: string): Promise<string>;
  prices(server: string): UsagePrice[];
  priceProblems(rows: UsagePrice[]): UsagePriceProblem[];
  savePrices(server: string, before: UsagePrice[], after: UsagePrice[]): Promise<void>;
}
export const Usage: UsageModule = { allow: real, useReset: real, prices: real, priceProblems: real, savePrices: real };
