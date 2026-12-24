// A `LiveList` over invented rows, for the fixtures of the areas.
import { signal, untracked } from "nsh";
import type { LiveList } from "../shell/live";

export interface FixtureList<R> extends LiveList<R> {
  all(): readonly R[];
  /** Replaces the rows; what Rust does with splices. */
  update(change: (rows: readonly R[]) => readonly R[]): void;
}

export function fixtureList<R>(rows: readonly R[], keyOf: (row: R) => string): FixtureList<R> {
  const byKey = (list: readonly R[]) => new Map(list.map((row) => [keyOf(row), row]));
  const held = signal<ReadonlyMap<string, R>>(byKey(rows));
  const last = byKey(rows);
  return {
    keys: () => [...held().keys()],
    row: (key) => held().get(key) ?? last.get(key)!,
    find: (key) => held().get(key),
    all: () => [...held().values()],
    update: (change) => {
      const next = byKey(change([...untracked(held).values()]));
      for (const [key, row] of next) last.set(key, row);
      held.set(next);
    },
  };
}
