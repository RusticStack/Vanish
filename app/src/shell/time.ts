// Times as text, the way the setting "Time format" says, and a clock for those that move.
import { cleanup, signal, type Signal } from "nsh";
import { setting } from "./settings";

interface Clock {
  now: Signal<number>;
  users: number;
  timer: number | null;
}

const clocks = new Map<number, Clock>();

/** The time, moving every `period` milliseconds while the caller lives. */
export function useClock(period: number): () => number {
  let clock = clocks.get(period);
  if (!clock) clocks.set(period, (clock = { now: signal(Date.now()), users: 0, timer: null }));
  const shared = clock;
  if (shared.users++ === 0) {
    shared.now.set(Date.now());
    shared.timer = setInterval(() => shared.now.set(Date.now()), period);
  }
  cleanup(() => {
    if (--shared.users > 0 || shared.timer === null) return;
    clearInterval(shared.timer);
    shared.timer = null;
  });
  return shared.now;
}

/** "14:05", "2:05 PM". Reactive. */
export function clockTime(at: number): string {
  const format = setting("timestampFormat");
  return new Date(at).toLocaleTimeString(undefined, {
    hour: format === "24-hour" ? "2-digit" : "numeric",
    minute: "2-digit",
    hour12: format === "locale" ? undefined : format === "12-hour",
  });
}

const steps: [number, string][] = [
  [365 * 86_400_000, "y"],
  [30 * 86_400_000, "mo"],
  [7 * 86_400_000, "w"],
  [86_400_000, "d"],
  [3_600_000, "h"],
  [60_000, "m"],
];

/** "3h ago", "just now". */
export function timeAgo(at: number, now = Date.now()): string {
  const past = now - at;
  for (const [size, unit] of steps) if (past >= size) return `${Math.floor(past / size)}${unit} ago`;
  return "just now";
}
