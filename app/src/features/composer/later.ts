// Messages sent while their computer was away: each stays its chat's draft and goes out once the
// computer is back (send-later.tsx).
import { signal, untracked } from "nsh";
import { draft, draftContexts, flushDrafts } from "../../shell/api";
import { loadPart, readPart, writePart } from "../../shell/draft-storage";
import type { Attachment, Modes, Target } from "./data";

export interface Later {
  /** The draft that holds the message. */
  key: string;
  target: Target;
  /** Sent with it each time, also by the next run of the app: the server takes an id once. */
  id: string;
  /** Do not send an edit made while the server was away without the user's agreement. */
  contents?: string;
  /** What it was sent with. The user may change the chat elsewhere before it goes out. */
  modes?: Modes;
}

const NAME = "vanish.send-later";
const kept = signal<readonly Later[]>([]);
loadPart(NAME, (stored) => {
  if (!stored) return;
  const value = JSON.parse(stored) as { list: Later[] };
  if (!Array.isArray(value.list)) throw new Error("Unreadable messages to send later");
  kept.set(value.list);
});

export const readLater = () => readPart(NAME);
export const contentsOf = (key: string, files: readonly Attachment[]) =>
  JSON.stringify([draft(key).trim(), draftContexts(key), files.map((file) => [file.preparedId ?? file.id, file.name, file.sizeBytes])]);

function change(list: readonly Later[]) {
  kept.set(list);
  writePart(NAME, () => JSON.stringify({ list: untracked(kept) }));
}

/** Reactive. */
export const sentLater = () => kept();
export const isSentLater = (key: string) => sentLater().some((item) => item.key === key);

/** The message that waits there. */
export const waitingAt = (key: string) => untracked(sentLater).find((item) => item.key === key);

export function forgetLater(key: string) {
  if (isSentLater(key)) change(sentLater().filter((item) => item.key !== key));
}

export function sendLater(message: Later) {
  if (!isSentLater(message.key)) change([...sentLater(), message]);
  void flushDrafts();
}
