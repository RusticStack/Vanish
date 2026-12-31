// Live data kept in Rust, as signals. Each area passes its own module of `vanish-native`;
// see ext/vanish-native/README.md.
import { batch, cleanup, signal, untracked, type Accessor, type Signal } from "nsh";
import type { ListChange } from "vanish-native";
import { toast } from "../ui";
import { recent } from "./recent";

type Listen<T> = (listener: (value: T) => void) => () => void;

/** A list whose rows stay in Rust until they are drawn. */
export interface LiveList<R> {
  /** Every key in order: give it to `List`, which moves the cells of rows that move. */
  keys(): readonly string[];
  /**
   * The row of a key taken from `keys()`. Changes redraw only what reads this row. None when the row left before it was
   * ever read: the change that takes its key away is on its way.
   */
  row(key: string): R | undefined;
  /** The row under any key, or undefined when the list has none. */
  find(key: string): R | undefined;
}

export function liveValue<T>(source: { now(): T; onChange(listener: () => void): () => void }): Accessor<T> {
  const value = signal(source.now());
  let over = false;
  // The value that comes along may be an older one: nsh does not keep calls from Rust in order. And one that was on
  // its way as the caller ended still arrives, when there may be nothing left to read.
  source.onChange(() => over || value.set(source.now()));
  cleanup(() => (over = true));
  return value;
}

// In addition to rows still on screen, keep this many recent reads.
const HELD = 512;

interface Held<R> {
  changes: Signal<number>;
  row: R | undefined;
  /** `row` has to be read again. */
  stale: boolean;
  /** Rust has no row under this key; `row` is its last content. */
  gone: boolean;
}

/** A list kept in Rust: its keys here, its rows as they are asked for. */
export function liveList<R>(source: { keys(): string[]; row(key: string): R | null; onChange: Listen<ListChange> }): LiveList<R> {
  const keys = signal<readonly string[]>(source.keys());
  const rows = recent<Held<R>>(HELD);

  const read = (key: string) => {
    const entry: Held<R> = rows.get(key) ?? { changes: signal(0), row: undefined, stale: true, gone: false };
    rows.set(key, entry);
    // NSH holds the entry through this closure until the reader goes away or runs
    // again. Keep its last frame across the cleanup that precedes a redraw.
    cleanup(() => {
      if (entry.stale) rows.set(key, entry);
    });
    entry.changes();
    if (!entry.stale) return entry;
    const row = source.row(key);
    entry.gone = row === null;
    // The cell of a row that just left may be drawn once more.
    if (row !== null) entry.row = row;
    entry.stale = false;
    return entry;
  };

  const redraw = (changed: Iterable<string>) => {
    for (const key of changed) {
      const entry = rows.get(key);
      if (!entry) continue;
      entry.stale = true;
      entry.changes.update((n) => n + 1);
    }
  };

  source.onChange((change) => {
    if (!change.splices.length) {
      batch(() => redraw(change.changed));
      return;
    }
    const moved = new Set<string>();
    batch(() => {
      const next = [...untracked(keys)];
      for (const { at, removed, keys: added } of change.splices) {
        for (const key of next.splice(at, removed, ...added)) if (rows.get(key)) moved.add(key);
        for (const key of added) if (rows.get(key)) moved.add(key);
      }
      keys.set(next);
      redraw(change.changed);
    });
    // Once the list has let go of the cells of rows that are gone.
    if (moved.size) {
      for (const key of moved) rows.retire(key);
      batch(() => redraw(moved));
    }
  });

  return {
    keys,
    row: (key) => read(key).row,
    find: (key) => {
      const entry = read(key);
      return entry.gone ? undefined : entry.row;
    },
  };
}

/** Waits for a command and says in a notice when it failed. True when it worked. */
export async function attempt(failure: string, command: Promise<unknown>): Promise<boolean> {
  try {
    await command;
    return true;
  } catch (error) {
    toast({ type: "error", title: failure, description: error instanceof Error ? error.message : String(error) });
    return false;
  }
}
