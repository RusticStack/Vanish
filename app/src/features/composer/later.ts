// Messages sent while their computer was away: each stays its chat's draft and goes out once the
// computer is back (send-later.tsx).
import { untracked } from "nsh";
import { remembered } from "../../shell/api";
import type { Target } from "./data";

export interface Later {
  /** The draft that holds the message. */
  key: string;
  target: Target;
  /** Sent with it each time, also by the next run of the app: the server takes an id once. */
  id: string;
}

const kept = remembered<{ list: readonly Later[] }>("vanish.send-later", "the messages to send later", { list: [] });

/** Reactive. */
export const sentLater = () => kept.now().list;
export const isSentLater = (key: string) => sentLater().some((item) => item.key === key);

/** The id of the message that waits there, or one for a message that goes out now. */
export const idOfMessage = (key: string) => untracked(sentLater).find((item) => item.key === key)?.id ?? crypto.randomUUID();

export function forgetLater(key: string) {
  if (isSentLater(key)) kept.change({ list: sentLater().filter((item) => item.key !== key) });
}

export function sendLater(key: string, target: Target, id: string) {
  if (!isSentLater(key)) kept.change({ list: [...sentLater(), { key, target, id }] });
}
