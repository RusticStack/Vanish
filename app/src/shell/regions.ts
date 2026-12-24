// F6 moves the focus from area to area: each area that can take it says how.
import { untracked } from "nsh";
import { scopedRegistry } from "./scoped";

const order = ["sidebar", "chat", "composer", "panel", "terminal"] as const;
export type Region = (typeof order)[number];

/** `typed` is what the user typed elsewhere: a field takes it as well. */
type Focus = (typed?: string) => void;

const targets = scopedRegistry<Focus>();
let last: Region | null = null;

/** Registers how to focus an area, while the caller lives. */
export function registerRegion(region: Region, focus: Focus) {
  targets.add([[region, focus]]);
}

export function focusRegion(region: Region, typed?: string) {
  last = region;
  untracked(() => targets.pick(region))?.(typed);
}

export function focusNextRegion(step: 1 | -1) {
  const present = order.filter((region) => untracked(() => targets.pick(region)));
  if (present.length === 0) return;
  const at = last === null ? -1 : present.indexOf(last);
  const next = at < 0 ? (step === 1 ? 0 : present.length - 1) : (at + step + present.length) % present.length;
  focusRegion(present[next]!);
}
