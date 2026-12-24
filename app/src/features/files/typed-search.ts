// A search that follows what is typed.
import { signal, type Accessor } from "nsh";

const REST = 120;

export interface TypedSearch {
  /** The rows on screen answer an older text than the one that is typed. */
  searching: Accessor<boolean>;
  /** Searches once typing rests. */
  soon: (rest?: number) => void;
  stop: () => void;
}

/** `search` shows its answer only while `current` says that no later one was started. */
export function typedSearch(search: (current: () => boolean) => Promise<void>): TypedSearch {
  const searching = signal(false);
  let timer: number | null = null;
  let started = 0;
  const cancel = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };
  const start = async () => {
    timer = null;
    const mine = ++started;
    const current = () => mine === started;
    await search(current);
    // Typing may have gone on while the answer was on its way.
    if (current()) searching.set(timer !== null);
  };
  return {
    searching,
    soon(rest = REST) {
      searching.set(true);
      cancel();
      timer = setTimeout(() => void start(), rest);
    },
    stop() {
      started++;
      cancel();
      searching.set(false);
    },
  };
}
