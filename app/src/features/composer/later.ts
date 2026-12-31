// Messages sent while their computer was away: each stays its chat's draft and goes out once the
// computer is back (send-later.tsx).
import { signal, untracked } from "nsh";
import { draft, draftContexts, flushDrafts, restoreContexts, restoreDraft, type DraftContext } from "../../shell/api";
import { loadPart, readPart, writePart } from "../../shell/draft-storage";
import type { Target } from "./data";

export interface Later {
  /** The draft that holds the message. */
  key: string;
  target: Target;
  /** Sent with it each time, also by the next run of the app: the server takes an id once. */
  id: string;
  /** Old queue entries lack the confirmed intent and require review. */
  confirmed?: boolean;
  contents?: string;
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

/** An older version could put the queue on disk ahead of the actual draft. */
export async function recoverLater(item: Later) {
  const { key, contents } = item;
  if (contents) {
    const [text, contexts] = JSON.parse(contents) as [string, DraftContext[]];
    if (typeof text !== "string" || !Array.isArray(contexts)) throw new Error("Unreadable message to send later");
    if (!draft(key)) restoreDraft(key, text);
    if (draft(key).trim() === text && !draftContexts(key).length) restoreContexts(key, contexts);
  }
  if (!(await flushDrafts())) throw new Error("Could not save the recovered draft");
  if (waitingAt(key) === item) forgetLater(key);
}

export async function sendLater({ key, target, id }: Pick<Later, "key" | "target" | "id">) {
  change([...sentLater().filter((item) => item.key !== key), { key, target, id, confirmed: true }]);
  await flushDrafts();
}
