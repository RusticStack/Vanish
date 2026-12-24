// Which terminals an area shows and how: groups are its tabs, a group's terminals share the
// area side by side or stacked. Pure functions; `state.ts` keeps the results.
import type { TerminalListing } from "vanish-native";

export const MAX_PER_GROUP = 4;

export interface Group {
  /** Stays while the group does, whatever closes in it. */
  id: string;
  terminals: readonly string[];
  stacked: boolean;
}

export interface Layout {
  groups: readonly Group[];
  active: string | null;
  /** What the server listed last, and in which of its runs. Kept with the tabs: a terminal can
   *  close while its chat is not on screen. */
  seen?: { run: string; terminals: readonly string[] };
}

export const EMPTY: Layout = { groups: [], active: null };

export const terminalsOf = (layout: Layout) => layout.groups.flatMap((group) => group.terminals);

export const activeGroup = (layout: Layout): Group | undefined =>
  layout.groups.find((group) => layout.active !== null && group.terminals.includes(layout.active)) ?? layout.groups[0];

export function activate(layout: Layout, terminal: string): Layout {
  return layout.active === terminal || !terminalsOf(layout).includes(terminal) ? layout : { ...layout, active: terminal };
}

/** A new tab at the end, and shown unless `quiet`. */
export function add(layout: Layout, terminal: string, quiet = false): Layout {
  if (terminalsOf(layout).includes(terminal)) return quiet ? layout : activate(layout, terminal);
  const groups = [...layout.groups, { id: terminal, terminals: [terminal], stacked: false }];
  return { ...layout, groups, active: quiet && layout.active !== null ? layout.active : terminal };
}

export const canSplit = (layout: Layout) => (activeGroup(layout)?.terminals.length ?? 0) < MAX_PER_GROUP;

/** Next to the active terminal. The whole group turns to the direction asked for last. */
export function split(layout: Layout, terminal: string, stacked: boolean): Layout {
  const group = activeGroup(layout);
  if (!group) return add(layout, terminal);
  if (!canSplit(layout) || terminalsOf(layout).includes(terminal)) return layout;
  const at = layout.active === null ? group.terminals.length : group.terminals.indexOf(layout.active) + 1;
  const next = { ...group, stacked, terminals: group.terminals.toSpliced(at, 0, terminal) };
  return { ...layout, groups: layout.groups.map((item) => (item === group ? next : item)), active: terminal };
}

/** The neighbor in its group takes over, else the one at its place in the list. */
export function close(layout: Layout, terminal: string): Layout {
  const all = terminalsOf(layout);
  const at = all.indexOf(terminal);
  if (at < 0) return layout;
  const group = layout.groups.find((item) => item.terminals.includes(terminal))!;
  const inGroup = group.terminals.indexOf(terminal);
  const groups = layout.groups
    .map((item) => (item === group ? { ...item, terminals: item.terminals.filter((id) => id !== terminal) } : item))
    .filter((item) => item.terminals.length > 0);
  const rest = all.filter((id) => id !== terminal);
  const heir = group.terminals[inGroup + 1] ?? group.terminals[inGroup - 1] ?? rest[Math.min(at, rest.length - 1)] ?? null;
  return { ...layout, groups, active: layout.active === terminal ? heir : layout.active };
}

/** The terminal before or after the active one, around the end. */
export function step(layout: Layout, by: 1 | -1): Layout {
  const all = terminalsOf(layout);
  const at = layout.active === null ? -1 : all.indexOf(layout.active);
  return at < 0 ? layout : { ...layout, active: all[(at + by + all.length) % all.length]! };
}

/** The layout after what the server lists now. */
export function follow(layout: Layout, now: TerminalListing, options: { elsewhere: ReadonlySet<string>; adopt: boolean }): Layout {
  const listed = now.terminals.map((terminal) => terminal.id);
  const { seen } = layout;
  let next = layout;
  // Closed by somebody else. A server that started anew has forgotten all of them, and they
  // start again with their history.
  if (seen?.run === now.run) {
    for (const id of seen.terminals) if (!listed.includes(id)) next = close(next, id);
  }
  for (const { id } of ended(now)) next = close(next, id);
  if (options.adopt) {
    for (const terminal of now.terminals) {
      if (!options.elsewhere.has(terminal.id) && terminal.exitCode !== 0) next = add(next, terminal.id, true);
    }
  }
  const same = seen?.run === now.run && seen.terminals.length === listed.length && listed.every((id) => seen.terminals.includes(id));
  return same || next.groups.length === 0 ? next : { ...next, seen: { run: now.run, terminals: listed } };
}

/** Shells that ended as they should: their terminal goes away by itself. */
export const ended = (listing: TerminalListing) => listing.terminals.filter((terminal) => terminal.exitCode === 0);

/** The number in an id of ours: "term-3". */
const numberOf = (terminal: string) => /^term(?:inal)?-(\d+)(?:-[\da-f-]{36})?$/i.exec(terminal)?.[1];

export const labelOf = (terminal: string) => {
  const number = numberOf(terminal);
  return number ? `Terminal ${number}` : terminal;
};

/** The lowest number that is free. `unsure`: the server's own were not seen, so its number
 *  may be taken there and the id gets a unique end. */
export function freeId(used: Iterable<string>, unsure: boolean): string {
  const numbers = new Set([...used].map(numberOf));
  let number = 1;
  while (numbers.has(String(number))) number += 1;
  return unsure ? `term-${number}-${crypto.randomUUID()}` : `term-${number}`;
}

/** Where a script runs: a shell of the drawer with nothing in it, the one in front first. */
export function idleTerminal(layout: Layout, listing: TerminalListing | null, closing: ReadonlySet<string>): string | null {
  const busy = new Map(listing?.terminals.map((terminal) => [terminal.id, terminal.busy || !terminal.running]));
  const idle = terminalsOf(layout).filter((id) => numberOf(id) !== undefined && busy.get(id) === false && !closing.has(id));
  return idle.find((id) => id === layout.active) ?? idle[0] ?? null;
}
