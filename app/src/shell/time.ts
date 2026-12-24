// Times as text, the way the setting "Time format" says.
import { setting } from "./settings";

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
