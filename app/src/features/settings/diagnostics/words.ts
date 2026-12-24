// Numbers of the diagnostics in words.
import { bytesText } from "../bytes";

export const percent = (value: number) => `${value >= 100 ? Math.round(value) : value.toFixed(1)}%`;
export const rate = (bytes: number) => `${bytesText(bytes)}/s`;

/** "340 ms", "2.4 s", "3m 12s". */
export function spanText(ms: number) {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)} s`;
  const seconds = Math.round(ms / 1000);
  return seconds < 3600 ? `${Math.floor(seconds / 60)}m ${seconds % 60}s` : `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m`;
}
