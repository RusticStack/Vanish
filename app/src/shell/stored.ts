// Values a panel remembers on this device, in one entry of the storage.
import { signal, Storage, untracked } from "nsh";

export interface Stored<T extends object> {
  now: () => T;
  change: (change: Partial<T>) => void;
}

/** `what` names the values in the log: "the files panel's view". */
export function remembered<T extends object>(key: string, what: string, initial: T): Stored<T> {
  const values = signal(initial);
  // What was changed before the stored values were read wins over them.
  let early: Partial<T> = {};
  const read = Storage.getItem(key)
    .then((text) => {
      const value: unknown = text ? JSON.parse(text) : null;
      if (typeof value === "object" && value !== null) values.set({ ...initial, ...(value as Partial<T>), ...early });
    })
    .catch((error) => console.warn(`${what} could not be read`, error));
  return {
    now: () => values(),
    change(change) {
      early = { ...early, ...change };
      values.update((now) => ({ ...now, ...change }));
      void read
        .then(() => Storage.setItem(key, JSON.stringify(untracked(values))))
        .catch((error) => console.warn(`${what} could not be saved`, error));
    },
  };
}
