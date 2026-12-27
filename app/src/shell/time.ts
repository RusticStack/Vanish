// Times as text, the way the setting "Time format" says, and a clock for those that move.
import { effect, lifecycle, signal, type Signal } from "nsh";
import { setting } from "./settings";

interface Clock {
  now: Signal<number>;
  users: number;
  timer: number;
}

const clocks = new Map<number, Clock>();

/** The time, moving every `period` milliseconds while the caller lives and the app is in view. */
export function useClock(period: number): () => number {
  let clock = clocks.get(period);
  if (!clock) clocks.set(period, (clock = { now: signal(Date.now()), users: 0, timer: 0 }));
  const shared = clock;
  const tick = () => shared.now.set(Date.now());
  if (shared.users === 0) tick();
  effect(() => {
    if (lifecycle() === "background") return;
    if (shared.users++ === 0) {
      tick();
      shared.timer = setInterval(tick, period);
    }
    return () => {
      if (--shared.users === 0) clearInterval(shared.timer);
    };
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

/** The time of a day to come, with the weekday unless it is within a day: "14:05", "Tue 14:05". */
export const dayTime = (at: number, now: number) =>
  at - now < 24 * 3_600_000 ? clockTime(at) : `${new Date(at).toLocaleDateString(undefined, { weekday: "short" })} ${clockTime(at)}`;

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

/** "in 20m", "in 3h", "in 2d": when a snoozed thread comes back. */
export function timeUntil(time: number, now: number): string {
  const minutes = Math.ceil(Math.max(0, time - now) / 60_000);
  if (minutes < 60) return `in ${Math.max(1, minutes)}m`;
  const hours = Math.round(minutes / 60);
  return hours < 24 ? `in ${hours}h` : `in ${Math.round(hours / 24)}d`;
}
