// A question to a server that is asked when a part opens, and again on request.
import { cleanup, effect, signal, untracked } from "nsh";

export interface Asked<T> {
  /** The last answer. It stays while a newer one is fetched. */
  value(): T | null;
  error(): string | null;
  busy(): boolean;
  again(): Promise<void>;
  /** Puts an answer in place that came another way, such as from a command. */
  put(value: T): void;
}

export const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** Asks now, and again whenever a signal that `load` reads changes. */
export function ask<T>(load: () => Promise<T>): Asked<T> {
  const value = signal<T | null>(null);
  const error = signal<string | null>(null);
  const busy = signal(false);
  let run = 0;
  cleanup(() => {
    run += 1;
  });
  const start = (answer: Promise<T>) => {
    const mine = ++run;
    busy.set(true);
    return answer.then(
      (next) => {
        if (mine !== run) return;
        value.set(next);
        error.set(null);
        busy.set(false);
      },
      (reason) => {
        if (mine !== run) return;
        error.set(errorText(reason));
        busy.set(false);
      },
    );
  };
  effect(() => {
    const answer = load();
    untracked(() => void start(answer));
  });
  return { value, error, busy, again: () => start(untracked(load)), put: (next) => { run += 1; value.set(next); error.set(null); busy.set(false); } };
}
