// Where the Usage page has its data from: Rust, or invented data in tests and pictures.
import { cleanup, type Accessor } from "nsh";
import { Live, Usage, UsageView, type UsageFilter, type UsageLimits, type UsagePrice, type UsagePriceProblem, type UsageProvider, type UsageReport } from "vanish-native";
import { liveValue } from "../../shell/api";
import { invented } from "./fixture";

export type * from "vanish-native";

/** What was used, and the limits, for a filter that can change. */
export interface UsageSource {
  report: Accessor<UsageReport>;
  limits: Accessor<UsageLimits>;
  show(filter: UsageFilter): void;
  /** Asks every picked server anew. */
  refresh(): void;
  /** The same report about one model alone. */
  model(provider: UsageProvider, model: string): UsageReport;
}

export interface UsageData {
  open(filter: UsageFilter): UsageSource;
  /** Lets a server read an account's own files, or forbids it. */
  allow(server: string, instance: string, allowed: boolean): Promise<void>;
  /** Uses a reset the vendor has granted. Says what came of it. */
  useReset(server: string, instance: string): Promise<string>;
  prices(server: string): readonly UsagePrice[];
  priceProblems(rows: readonly UsagePrice[]): readonly UsagePriceProblem[];
  savePrices(server: string, before: readonly UsagePrice[], after: readonly UsagePrice[]): Promise<void>;
}

const live: UsageData = {
  open(filter) {
    const source = new UsageView(filter);
    cleanup(() => source.dispose());
    return {
      report: liveValue({ now: () => source.now(), onChange: (listener: (report: UsageReport) => void) => source.onChange(listener) }),
      limits: liveValue({ now: () => source.limits(), onChange: (listener: (limits: UsageLimits) => void) => source.onLimits(listener) }),
      show: (next) => source.show(next),
      refresh: () => source.refresh(),
      model: (provider, model) => source.model(provider, model),
    };
  },
  allow: (server, instance, allowed) => Usage.allow(server, instance, allowed),
  useReset: (server, instance) => Usage.useReset(server, instance),
  prices: (server) => Usage.prices(server),
  priceProblems: (rows) => Usage.priceProblems([...rows]),
  savePrices: (server, before, after) => Usage.savePrices(server, [...before], [...after]),
};

export const usage: UsageData = Live.fixtures() ? invented() : live;
