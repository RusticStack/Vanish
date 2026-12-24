// The turns of a chat, by the user's messages: which are in view, and the ones before and after.
import { computed, type Accessor } from "nsh";
import type { Position } from "./Timeline";
import { once, type ChatView } from "./view";

export interface Turns {
  /** The first turn whose message is in view, else the last one above. */
  current: Accessor<number | null>;
  /** Something of it is in view. */
  shows(turn: number): boolean;
  previous: Accessor<number | null>;
  next: Accessor<number | null>;
  go(turn: number): void;
}

export function turnsOf(view: ChatView, position: Accessor<Position | null>): Turns {
  const places = computed(() => new Map(view.rows.keys().map((key, at) => [key, at])));
  const starts = computed(() => view.marks().map((mark) => places().get(mark.key) ?? 0));
  const span = computed((): readonly [number, number] | null => {
    const seen = position()?.inView();
    const first = seen && places().get(seen.first);
    const last = seen && places().get(seen.last);
    return first == null || last == null ? null : [first, last];
  });
  const current = computed(() => {
    const seen = span();
    if (!seen) return null;
    const next = starts().findIndex((start) => start >= seen[0]);
    if (next >= 0 && starts()[next]! <= seen[1]) return next;
    const above = (next < 0 ? starts().length : next) - 1;
    return above < 0 ? null : above;
  });
  const beside = (step: number) => {
    const at = current();
    return at === null || !view.marks()[at + step] ? null : at + step;
  };
  return {
    current,
    shows(turn) {
      const seen = span();
      const end = starts()[turn + 1];
      return seen !== null && starts()[turn]! <= seen[1] && (end === undefined || end > seen[0]);
    },
    previous: computed(() => beside(-1)),
    next: computed(() => (position()?.atEnd() ? null : beside(1))),
    go(turn) {
      const mark = once(view.marks)[turn];
      if (mark) view.goTo(mark.key);
    },
  };
}
