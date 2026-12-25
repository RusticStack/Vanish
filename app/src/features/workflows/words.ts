// Times and counts of runs as text, and the clock they are told by.
import { cleanup, computed, effect, lifecycle, signal, type Accessor } from "nsh";

/** "340ms", "4.2s", "3m 5s", "2h 10m 0s". */
export function duration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "0ms";
  if (ms < 1000) return `${Math.max(1, Math.round(ms))}ms`;
  if (ms < 10_000) return `${Math.round(ms / 100) / 10}s`;
  const total = Math.round(ms / 1000);
  if (total < 60) return `${total}s`;
  const [hours, minutes, seconds] = [Math.floor(total / 3600), Math.floor((total % 3600) / 60), total % 60];
  if (hours === 0) return `${minutes}m ${seconds}s`;
  if (minutes > 0) return `${hours}h ${minutes}m ${seconds}s`;
  return seconds > 0 ? `${hours}h ${seconds}s` : `${hours}h`;
}

/** The same for a column: tenths below ten seconds, except on a whole second. */
export function stepTime(ms: number): string {
  if (ms < 9950 && ms % 1000 !== 0) return `${(Math.max(ms, 100) / 1000).toFixed(1)}s`;
  const seconds = Math.round(ms / 1000);
  return seconds < 60 ? `${seconds}s` : duration(ms);
}

/** What still counts is told to the second. */
export const wholeSeconds = (ms: number) => Math.max(1000, Math.round(ms / 1000) * 1000);

/** How long something took, or takes so far. */
export const lasted = (startedAt: number, endedAt: number | null | undefined, now: number) =>
  endedAt == null ? wholeSeconds(now - startedAt) : Math.max(0, endedAt - startedAt);

/** "3rd try". */
export function nthTry(count: number) {
  const teen = count % 100 > 10 && count % 100 < 14;
  return `${count}${teen ? "th" : (["th", "st", "nd", "rd"][count % 10] ?? "th")} try`;
}

export const counted = (count: number, one: string) => `${count} ${count === 1 ? one : `${one}s`}`;

/** Two letters and one of `colors` colors for a workflow, the same wherever it shows. */
export function chip(workflow: string, colors: number) {
  const words = workflow.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const letters = words.length > 1 ? words[0]![0]! + words[1]![0]! : (words[0] ?? workflow).slice(0, 2);
  let hash = 0;
  for (const character of workflow) hash = (hash * 31 + character.codePointAt(0)!) % 9973;
  return { letters: letters.toUpperCase(), color: hash % colors };
}

/** The time now: by the second while something runs, else by the minute. */
export function clock(running: () => boolean): Accessor<number> {
  const beats = signal(0);
  const fast = computed(running);
  effect(() => {
    if (lifecycle() === "background") return;
    const timer = setInterval(() => beats.update((n) => n + 1), fast() ? 1000 : 60_000);
    cleanup(() => clearInterval(timer));
  });
  return computed(() => {
    beats();
    fast();
    lifecycle();
    return Date.now();
  });
}
