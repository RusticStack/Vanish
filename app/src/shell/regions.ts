// F6 moves the focus from area to area: each area that can take it says how.
import { untracked } from "nsh";
import { scopedRegistry } from "./scoped";

const order = ["sidebar", "chat", "page", "composer", "panel", "terminal"] as const;
export type Region = (typeof order)[number];

/** What the user did elsewhere that a field takes as well. */
export type Typed = { text: string } | "paste";
type Focus = (typed?: Typed) => void;

interface Target {
  focus: Focus;
  focused?: () => boolean;
}

const targets = scopedRegistry<Target>();
let last: Region | null = null;

/** Registers how to focus an area, while the caller lives. `focused` says that the focus is in it. */
export function registerRegion(region: Region, focus: Focus, focused?: () => boolean) {
  targets.add([[region, { focus, focused }]]);
}

export function focusRegion(region: Region, typed?: Typed) {
  last = region;
  untracked(() => targets.pick(region))?.focus(typed);
}

export function focusNextRegion(step: 1 | -1) {
  // Only the areas of the window in front: F6 does not leave a popped-out chat.
  const own = new Map(order.map((region) => [region, untracked(() => targets.own(region))] as const));
  const present = order.filter((region) => own.get(region));
  if (present.length === 0) return;
  const now = present.find((region) => untracked(() => own.get(region)?.focused?.())) ?? last;
  const at = now === null ? -1 : present.indexOf(now);
  const next = at < 0 ? (step === 1 ? 0 : present.length - 1) : (at + step + present.length) % present.length;
  focusRegion(present[next]!);
}
