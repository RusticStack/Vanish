// What the Usage page shows. The choices are kept on this device.
import { signal } from "nsh";
import { remembered, setting } from "../../shell/api";
import type { UsageFilter, UsageProvider, UsageSource } from "./data";

export type Metric = "limits" | "cost" | "tokens";
export type Days = 1 | 7 | 30 | 90;

export const allProviders: readonly UsageProvider[] = ["codex", "claude", "antigravity"];
export const periods: readonly { days: Days; label: string; command: string; title: string }[] = [
  { days: 1, label: "24 hours", command: "usage.period.day", title: "Usage of the past 24 hours" },
  { days: 7, label: "7 days", command: "usage.period.week", title: "Usage of 7 days" },
  { days: 30, label: "30 days", command: "usage.period.month", title: "Usage of 30 days" },
  { days: 90, label: "90 days", command: "usage.period.quarter", title: "Usage of 90 days" },
];

const choices = remembered<{ metric: Metric; days: Days; hidden: readonly UsageProvider[] }>("vanish.usage", "the choices of the Usage page", {
  metric: "limits",
  days: 30,
  hidden: [],
});

export const metric = () => choices.now().metric;
export const days = () => choices.now().days;
export const hidden = () => choices.now().hidden;
export const setMetric = (next: Metric) => choices.change({ metric: next });
export const setDays = (next: Days) => choices.change({ days: next });
export const setHidden = (next: readonly UsageProvider[]) => choices.change({ hidden: next });

/** The picked servers; null means all, those that come later too. */
export const servers = signal<readonly string[] | null>(null);

/** The data of the page while it is mounted, for the bar above it. */
export const source = signal<UsageSource | null>(null);

/** Whether hours read "2 PM" here. */
function halfDays(): boolean {
  const format = setting("timestampFormat");
  return format === "locale" ? /[ap]\.?\s?m/i.test(new Date().toLocaleTimeString()) : format === "12-hour";
}

export const filter = (): UsageFilter => ({
  days: days(),
  servers: servers() ? [...servers()!] : null,
  hidden: [...hidden()],
  hour12: halfDays(),
  limits: metric() === "limits",
});

/** The model whose dialog is open. */
export const openModel = signal<{ provider: UsageProvider; model: string } | null>(null);
/** The price table is open; with a model, on a row for it. */
export const openPrices = signal<{ model: string } | null>(null);
