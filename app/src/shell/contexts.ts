// What a composer's draft carries beside its text: comments on code, excerpts of a terminal,
// files. Added by the files, diff and terminal panels, shown and sent by the composer. The
// fields are those of `composer_context.rs` in vanish-contracts.
import { signal, Storage, untracked, type Signal } from "nsh";
import { chatKey, type ChatRef } from "./client";
import { draftCarries } from "./drafts";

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

/** A note on a page of the chat's browser. */
export interface PageNote extends Base {
  kind: "preview-annotation";
  pageUrl: string;
  pageTitle: string | null;
  comment: string;
  /** "1 selected element, 2 marked regions". */
  targetSummary: string;
  /** The rest of its record, as Rust made it. */
  details: unknown;
}

/** The answer a message replies to, as Rust made the record. A draft has one at most. */
export interface ReplyTo extends Base {
  kind: "response";
  itemId: string;
  citation: { text: string };
  subagents?: unknown;
}

export type DraftContext = ReviewComment | TerminalExcerpt | FileMention | PageNote | ReplyTo;

export const contextLimits = { label: 200, path: 2048, comment: 16_000, excerpt: 32_000, pageNote: 8_000 };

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
  draftCarries(key, "contexts", after.length);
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

/** The same, also for a draft that nothing has shown since the start. */
export async function readContexts(key: string) {
  const list = entry(key);
  await reads.get(key);
  return untracked(list);
}

let serial = 0;
/** An id of the form the server takes. */
export const contextId = () => `c${Date.now().toString(36)}${(serial++).toString(36)}`;

/** Adds one, or replaces the one with the same id, or the answer that was replied to before. */
export const putContext = (key: string, context: DraftContext) => {
  const same = (item: DraftContext) => item.id === context.id || (item.kind === "response" && context.kind === "response");
  change(key, (list) => (list.some(same) ? list.map((item) => (same(item) ? context : item)) : [...list, context]));
};

export const removeContext = (key: string, id: string) =>
  change(key, (list) => (list.some((item) => item.id === id) ? list.filter((item) => item.id !== id) : list));

/** They go to another draft with its text. */
export function moveContexts(from: string, to: string) {
  if (from === to) return;
  const move = () => {
    for (const context of untracked(entry(from))) putContext(to, context);
    clearContexts(from);
  };
  move();
  // What was kept before the app was started may not be read yet.
  void reads.get(from)!.then(move);
}

/** The window of another program that a picture shows. The agent is told it. */
export interface CapturedWindow {
  app: string;
  title: string;
  /** ISO time. */
  takenAt: string;
}

/** A file made in the app, such as the picture of a page note, or one another app of the phone shared. */
export type DraftFile = { name: string; bytes: Uint8Array; window?: CapturedWindow } | { path: string };

interface Offer {
  files: readonly DraftFile[];
  /** The message goes out with them. */
  send: boolean;
}

const offers = new Map<string, Offer>();
/** Counts them. Whoever takes one writes no signal, so that an effect may do it. */
const offered = signal(0);

/** Attaches files to a draft as soon as its composer is there, which then sends it if asked to. */
export function offerFiles(key: string, files: readonly DraftFile[], send = false) {
  const before = offers.get(key);
  offers.set(key, { files: [...(before?.files ?? []), ...files], send: send || before?.send === true });
  offered.update((count) => count + 1);
}

/** For the composer: what was offered to its draft, once. Reactive. */
export function takeOfferedFiles(key: string): Offer | null {
  offered();
  const offer = offers.get(key) ?? null;
  offers.delete(key);
  return offer;
}

/** After the message was sent. */
export const clearContexts = (key: string) => change(key, (list) => (list.length > 0 ? NONE : list));
