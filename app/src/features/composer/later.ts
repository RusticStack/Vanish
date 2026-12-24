// Messages sent while their computer was away: each stays its chat's draft and goes out once the
// computer is back (send-later.tsx).
import { remembered } from "../../shell/api";
import type { Target } from "./data";

export interface Later {
  /** The draft that holds the message. */
  key: string;
  target: Target;
}

const kept = remembered<{ list: readonly Later[] }>("vanish.send-later", "the messages to send later", { list: [] });

/** Reactive. */
export const sentLater = () => kept.now().list;
export const isSentLater = (key: string) => sentLater().some((item) => item.key === key);

export function forgetLater(key: string) {
  if (isSentLater(key)) kept.change({ list: sentLater().filter((item) => item.key !== key) });
}

export function sendLater(key: string, target: Target) {
  if (!isSentLater(key)) kept.change({ list: [...sentLater(), { key, target }] });
}
