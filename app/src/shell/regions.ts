// F6 moves the focus from area to area: each area that can take it says how.
import { cleanup } from "nsh";

const order = ["sidebar", "chat", "composer", "panel", "terminal"] as const;
export type Region = (typeof order)[number];

const targets = new Map<Region, () => void>();
let last: Region | null = null;

/** Registers how to focus an area, while the caller lives. */
export function registerRegion(region: Region, focus: () => void) {
  targets.set(region, focus);
  cleanup(() => {
    if (targets.get(region) === focus) targets.delete(region);
  });
}

export function focusRegion(region: Region) {
  last = region;
  targets.get(region)?.();
}

export function focusNextRegion(step: 1 | -1) {
  const present = order.filter((region) => targets.has(region));
  if (present.length === 0) return;
  const at = last === null ? -1 : present.indexOf(last);
  const next = at < 0 ? (step === 1 ? 0 : present.length - 1) : (at + step + present.length) % present.length;
  focusRegion(present[next]!);
}
