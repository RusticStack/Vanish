// What a composer's draft carries beside its text: comments on code, excerpts of a terminal,
// files. Added by the files, diff and terminal panels, shown and sent by the composer. The
// fields are those of `composer_context.rs` in vanish-contracts.
import { signal, untracked, type Signal } from "nsh";
import { chatKey, type ChatRef } from "./client";
import { draftCarries } from "./drafts";
import { loadPart, readPart, writePart } from "./draft-storage";

interface Base {
  id: string;
  /** What the chip says: "app.ts L12 to L18". */
  label: string;
}

/** A comment on lines of a file or a diff. Without `text` it is a quote. */
export interface ReviewComment extends Base {
  kind: "review-comment";
  /** What was on screen, such as "file:<path>", "unstaged" or "commit:<sha>". */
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

interface TerminalExcerpt extends Base {
  kind: "terminal";
  terminalId: string;
  terminalLabel: string;
  lineStart: number;
  lineEnd: number;
  text: string;
}

interface FileMention extends Base {
  kind: "mention";
  path: string;
}

/** A note on a page of the chat's browser. */
interface PageNote extends Base {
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
interface ReplyTo extends Base {
  kind: "response";
  itemId: string;
  citation: { text: string };
  subagents?: unknown;
}

export type DraftContext = ReviewComment | TerminalExcerpt | FileMention | PageNote | ReplyTo;

/** `lines`: those a comment is about. */
export const contextLimits = { label: 200, comment: 16_000, lines: 32_000, excerpt: 32_000, pageNote: 8_000 };

/** The key of a composer's draft: its chat, or the new chat of a project. */
export const draftKey = (target: { chat: ChatRef | null; server: string; projectId: string | null }) =>
  target.chat ? chatKey(target.chat) : `new/${target.server}/${target.projectId ?? ""}`;

const PREFIX = "vanish.contexts.";
const NONE: readonly DraftContext[] = [];
const all = new Map<string, Signal<readonly DraftContext[]>>();

function merged(before: readonly DraftContext[], added: readonly DraftContext[]) {
  const known = new Set(added.map((context) => context.id));
  return [...before.filter((item) => !known.has(item.id)), ...added];
}

function entry(key: string) {
  let list = all.get(key);
  if (list) return list;
  const made = signal(NONE);
  all.set(key, (list = made));
  loadPart(PREFIX + key, (stored) => {
    if (!stored) return;
    const parsed: unknown = JSON.parse(stored);
    if (!Array.isArray(parsed)) throw new Error("Unreadable saved contexts");
    const contexts = merged(parsed as DraftContext[], untracked(made));
    made.set(contexts);
    draftCarries(key, "contexts", contexts.length);
  });
  return list;
}

function change(key: string, next: (list: readonly DraftContext[]) => readonly DraftContext[]) {
  const list = entry(key);
  const before = untracked(list);
  const after = next(before);
  if (after === before) return;
  list.set(after);
  draftCarries(key, "contexts", after.length);
  writePart(PREFIX + key, () => {
    const now = untracked(list);
    return now.length > 0 ? JSON.stringify(now) : null;
  });
}

/** What the draft carries, in the order it was added. Reactive. */
export const draftContexts = (key: string) => entry(key)();

/** The same, also for a draft that nothing has shown since the start. */
export async function readContexts(key: string) {
  const list = entry(key);
  await readPart(PREFIX + key);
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

/** Keep newer edits to a comment that was also on its way. */
export function restoreContexts(key: string, older: readonly DraftContext[]) {
  if (older.length) change(key, (list) => merged(older, list));
}

export function copyContexts(from: string, to: string) {
  const list = untracked(entry(from));
  if (list.length) change(to, (current) => merged(current, list));
  return () => {
    if (list.length) change(from, (current) => current.filter((item) => !list.includes(item)));
  };
}

/** Both slots have been read before the transfer, including when restoring a stash. */
export function moveContexts(from: string, to: string) {
  if (from !== to) copyContexts(from, to)();
}

/** The window of another program that a picture shows. The agent is told it. */
interface CapturedWindow {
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

export const clearContexts = (key: string) => change(key, (list) => (list.length > 0 ? NONE : list));
