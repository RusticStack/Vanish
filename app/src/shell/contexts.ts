// What a composer's draft carries beside its text: comments on code, excerpts of a terminal,
// files. Added by the files, diff and terminal panels, shown and sent by the composer. The
// fields are those of `composer_context.rs` in vanish-contracts.
import { signal, Storage, untracked, type Signal } from "nsh";
import { chatKey, type ChatRef } from "./client";

interface Base {
  id: string;
  /** What the chip says: "app.ts L12 to L18". */
  label: string;
}

/** A comment on lines of a file or a diff. Without `text` it is a quote. */
export interface ReviewComment extends Base {
  kind: "review-comment";
  /** What was on screen: "file", "branch", "unstaged", "commit:<sha>", "turn:<n>". */
  sectionId: string;
  sectionTitle: string;
  filePath: string;
  /** From 0, both included. */
  startIndex: number;
  endIndex: number;
  /** "L12 to L18", "+12". */
  rangeLabel: string;
  text: string;
  /** The lines the comment is about. */
  diff: string;
  /** The language of `diff`: "diff", or the file's own. */
  fenceLanguage: string;
}

export interface TerminalExcerpt extends Base {
  kind: "terminal";
  terminalId: string;
  terminalLabel: string;
  lineStart: number;
  lineEnd: number;
  text: string;
}

export interface FileMention extends Base {
  kind: "mention";
  path: string;
}

export type DraftContext = ReviewComment | TerminalExcerpt | FileMention;

export const contextLimits = { label: 200, path: 2048, comment: 16_000, excerpt: 32_000 };

/** The key of a composer's draft: its chat, or the new chat of a project. */
export const draftKey = (target: { chat: ChatRef | null; server: string; projectId: string | null }) =>
  target.chat ? chatKey(target.chat) : `new/${target.server}/${target.projectId ?? ""}`;

const PREFIX = "vanish.contexts.";
const NONE: readonly DraftContext[] = [];
const all = new Map<string, Signal<readonly DraftContext[]>>();
// An addition before the stored ones were read must not hide them.
const reads = new Map<string, Promise<void>>();

function entry(key: string) {
  let list = all.get(key);
  if (list) return list;
  const made = signal(NONE);
  all.set(key, (list = made));
  reads.set(
    key,
    Storage.getItem(PREFIX + key)
      .then((stored) => {
        if (!stored) return;
        const parsed: unknown = JSON.parse(stored);
        if (!Array.isArray(parsed)) return;
        const known = new Set(untracked(made).map((context) => context.id));
        made.set([...(parsed as DraftContext[]).filter((context) => !known.has(context.id)), ...untracked(made)]);
      })
      .catch((error) => console.warn("the contexts of a draft could not be read", error)),
  );
  return list;
}

function change(key: string, next: (list: readonly DraftContext[]) => readonly DraftContext[]) {
  const list = entry(key);
  const before = untracked(list);
  const after = next(before);
  if (after === before) return;
  list.set(after);
  void reads
    .get(key)!
    .then(() => {
      const now = untracked(list);
      return now.length > 0 ? Storage.setItem(PREFIX + key, JSON.stringify(now)) : Storage.removeItem(PREFIX + key);
    })
    .catch((error) => console.warn("the contexts of a draft could not be saved", error));
}

/** What the draft carries, in the order it was added. Reactive. */
export const draftContexts = (key: string) => entry(key)();

let serial = 0;
/** An id of the form the server takes. */
export const contextId = () => `c${Date.now().toString(36)}${(serial++).toString(36)}`;

/** Adds one, or replaces the one with the same id. */
export const putContext = (key: string, context: DraftContext) =>
  change(key, (list) => (list.some((item) => item.id === context.id) ? list.map((item) => (item.id === context.id ? context : item)) : [...list, context]));

export const removeContext = (key: string, id: string) =>
  change(key, (list) => (list.some((item) => item.id === id) ? list.filter((item) => item.id !== id) : list));

/** They go to another draft with its text. */
export function moveContexts(from: string, to: string) {
  if (from === to) return;
  for (const context of untracked(entry(from))) putContext(to, context);
  clearContexts(from);
}

/** After the message was sent. */
export const clearContexts = (key: string) => change(key, (list) => (list.length > 0 ? NONE : list));
