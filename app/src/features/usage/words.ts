// Money, tokens, shares and times as text.
import type { UsageLimitWindow, UsageProvider } from "vanish-native";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

const grouped = (digits: string) => digits.replace(/\B(?=(\d{3})+(?!\d))/g, ",");

/** "$1,234.56" */
export function dollars(value: number): string {
  const [whole, cents] = Math.abs(value).toFixed(2).split(".");
  return `${value < 0 ? "-" : ""}$${grouped(whole!)}.${cents}`;
}

/** "12,345" */
export const count = (value: number) => `${value < 0 ? "-" : ""}${grouped(String(Math.abs(Math.round(value))))}`;

const units = ["K", "M", "B", "T"];

/** "1.23M", three digits at most. */
export function tokens(value: number): string {
  const size = Math.abs(value);
  if (Math.round(size) < 1000) return count(value);
  let unit = 0;
  // The unit is chosen after rounding, so 999,999 reads "1M" and not "1000K".
  while (size / 1000 ** (unit + 1) >= 999.5 && unit < units.length - 1) unit += 1;
  const scaled = size / 1000 ** (unit + 1);
  const digits = scaled >= 100 ? 0 : scaled >= 10 ? 1 : 2;
  return `${value < 0 ? "-" : ""}${scaled.toFixed(digits).replace(/\.0+$/, "")}${units[unit]}`;
}

/** "12.3%". What is not nothing never reads "0.0%", and what is not all never "100.0%". */
export function percent(share: number): string {
  const value = share * 100;
  if (value > 0 && value < 0.1) return "<0.1%";
  if (value > 99.9 && value < 100) return ">99.9%";
  return `${value.toFixed(1)}%`;
}

export const plural = (value: number, one: string, many = `${one}s`) => `${count(value)} ${Math.round(value) === 1 ? one : many}`;

/** "2d 4h", "2h 5m", "7m". Less than a minute is still one. */
export function duration(ms: number): string {
  const days = Math.floor(ms / DAY);
  const hours = Math.floor((ms % DAY) / HOUR);
  const minutes = Math.floor((ms % HOUR) / MINUTE);
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${minutes}m`;
  return `${ms > 0 ? Math.max(1, minutes) : 0}m`;
}

/** When a limit starts over; null when its program does not say. */
export function resets(window: UsageLimitWindow, now: number): string | null {
  const at = window.resetsAt;
  if (at === undefined || at === null) return null;
  if (at <= now) return "Resets now";
  return at - now < MINUTE ? "Resets in a moment" : `Resets in ${duration(at - now)}`;
}

/** How much of the limit even use would have taken by now, 0 to 100. */
export function evenPercent(window: UsageLimitWindow, now: number): number | null {
  if (!window.resetsAt || !window.minutes) return null;
  const length = window.minutes * MINUTE;
  return Math.max(0, Math.min(1, (length - (window.resetsAt - now)) / length)) * 100;
}

/** Whether the limit is used up faster than its time goes by. */
export function pace(window: UsageLimitWindow, now: number): "ahead" | "on" | "under" | null {
  const even = evenPercent(window, now);
  if (even === null) return null;
  const gap = window.usedPercent - even;
  return gap > 5 ? "ahead" : gap < -5 ? "under" : "on";
}

export const paceWords = { ahead: "Faster than its time", on: "On pace", under: "Slower than its time" };

export const providerNames: Record<UsageProvider, string> = { codex: "Codex", claude: "Claude Code", antigravity: "Antigravity" };

/** The driver of an account, when it is one with a mark of its own. */
export function providerOf(driver: string | null | undefined): UsageProvider | null {
  if (driver === "claudeAgent") return "claude";
  return driver === "codex" || driver === "antigravity" ? driver : null;
}

/** Ticks from zero to at least `peak`, at 1, 2 or 5 of a power of ten and never closer than `least`. */
export function scale(peak: number, least: number): { max: number; ticks: number[] } {
  if (peak <= 0) return { max: 1, ticks: [0] };
  const raw = peak / 4;
  const power = 10 ** Math.floor(Math.log10(raw));
  const step = Math.max([1, 2, 5, 10].map((times) => times * power).find((size) => size >= raw * (1 - 1e-9))!, least);
  const steps = Math.ceil(peak / step - 1e-9);
  return { max: steps * step, ticks: Array.from({ length: steps + 1 }, (_, index) => index * step) };
}
