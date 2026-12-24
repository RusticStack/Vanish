// Live data kept in Rust, as signals. Each area passes its own module of `vanish-native`;
// see ext/vanish-native/README.md.
import { batch, cleanup, signal, untracked, type Accessor, type Signal } from "nsh";
import type { ListChange } from "vanish-native";
import { toast } from "../ui";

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

/** A value kept in Rust. */
export function liveValue<T>(source: { now(): T; onChange: Listen<T> }): Accessor<T> {
  const value = signal(source.now());
  let over = false;
  // The value that comes along may be an older one: nsh does not keep calls from Rust in order. And one that was on
  // its way as the caller ended still arrives, when there may be nothing left to read.
  source.onChange(() => over || value.set(source.now()));
  cleanup(() => (over = true));
  return value;
}

/** A text kept in Rust that grows as it streams. */
export function liveText(source: { now(): string; onChange: Listen<{ at: number; text: string }> }): Accessor<string> {
  const value = signal(source.now());
  source.onChange((change) => value.update((text) => text.slice(0, change.at) + change.text));
  return value;
}

// Rows read and not on screen any more are read again beyond this many; that is cheap.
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
  const rows = new Map<string, Held<R>>();
  let fresh = 0;

  const read = (key: string) => {
    let entry = rows.get(key);
    if (!entry) rows.set(key, (entry = { changes: signal(0), row: undefined, stale: true, gone: false }));
    entry.changes();
    if (!entry.stale) return entry;
    if (fresh >= HELD) {
      for (const other of rows.values()) {
        other.stale = true;
        other.row = undefined;
      }
      fresh = 0;
    }
    const row = source.row(key);
    entry.gone = row === null;
    // The cell of a row that just left may be drawn once more.
    if (row !== null) entry.row = row;
    entry.stale = false;
    fresh += 1;
    return entry;
  };

  const redraw = (changed: readonly string[]) => {
    for (const key of changed) {
      const entry = rows.get(key);
      if (!entry) continue;
      entry.stale = true;
      entry.changes.update((n) => n + 1);
    }
  };

  source.onChange((change) => {
    const moved: string[] = [];
    batch(() => {
      if (change.splices.length > 0) {
        const next = [...untracked(keys)];
        for (const { at, removed, keys: added } of change.splices) {
          moved.push(...next.splice(at, removed, ...added), ...added);
        }
        keys.set(next);
      }
      redraw(change.changed);
    });
    // Once the list has let go of the cells of rows that are gone.
    batch(() => redraw(moved));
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
