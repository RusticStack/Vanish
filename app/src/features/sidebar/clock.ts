// Times as rows show them. A clock runs only while something on screen reads it.
import { setting } from "../../shell/api";
import { useClock } from "../../shell/time";

export { useClock };

export const MINUTE = 60_000;

/** Whether times are written as 13:00 and not as 1:00 PM. */
export function hour24(): boolean {
  const format = setting("timestampFormat");
  return format === "locale" ? /13/.test(new Date(2000, 0, 1, 13).toLocaleTimeString()) : format === "24-hour";
}

/** "now", "5m", "3h", "2d". */
export function ago(time: number, now: number): string {
  const minutes = Math.floor(Math.max(0, now - time) / MINUTE);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours}h` : `${Math.floor(hours / 24)}d`;
}

/** "12s", "5m", "1h 20m": how long something has been going on. */
export function lasting(since: number, now: number): string {
  const seconds = Math.max(0, Math.floor((now - since) / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

/** "in 20m", "in 3h", "in 2d": when a snoozed thread comes back. */
export function until(time: number, now: number): string {
  const minutes = Math.ceil(Math.max(0, time - now) / MINUTE);
  if (minutes < 60) return `in ${Math.max(1, minutes)}m`;
  const hours = Math.round(minutes / 60);
  return hours < 24 ? `in ${hours}h` : `in ${Math.round(hours / 24)}d`;
}
