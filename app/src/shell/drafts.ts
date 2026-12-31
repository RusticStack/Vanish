// What is being typed in each composer, saved as it is typed so it outlives a crash.
import { computed, signal, untracked, type Signal } from "nsh";
import { draftValues, editPart, flushParts, loadPart, readPart, writePart } from "./draft-storage";

const PREFIX = "vanish.draft.";
// Typing is saved this long after its first unsaved change, at the latest.
const DELAY = 250;

/** A new chat with text that is not sent. */
interface UnsentChat {
  /** Its draft key. */
  key: string;
  /** The first line, cut; without text what it carries. */
  preview: string;
  /** When its first text was typed. */
  startedAt: number;
  /** How much it carries besides its text. */
  files?: number;
  contexts?: number;
  /** A new location reserved before Rust can transfer file ownership. */
  incoming?: boolean;
  /** A parked draft can own tabs or terminals even without any writing. */
  tools?: boolean;
}

const NEW = "new/";
const LISTED = "vanish.unsent-chats";
const PREVIEW = 160;

const unsent = signal<readonly UnsentChat[]>([]);

const DISCARDED = "/#discarded-";
const isDiscarded = ({ key }: UnsentChat) => key.includes(DISCARDED);

/** New chats with text or something attached, newest first. It follows typing a little behind, so a list that shows
 *  them is not redrawn at every key. */
export const unsentChats = computed(() => unsent().filter((item) => !item.incoming && !isDiscarded(item)));
/** The keys of those that wait to be forgotten. */
export const discardedDrafts = () => unsent().filter((item) => !item.incoming && isDiscarded(item)).map((item) => item.key);
export const interruptedMoves = () => unsent().filter((item) => item.incoming).map((item) => item.key);

const isUnsent = (item: unknown): item is UnsentChat =>
  typeof item === "object" && item !== null &&
  typeof (item as UnsentChat).key === "string" &&
  typeof (item as UnsentChat).preview === "string" &&
  typeof (item as UnsentChat).startedAt === "number";

const TYPED = "vanish.chats-with-text";
const typedIn = signal<ReadonlySet<string>>(new Set());

/** Something unsent stands in the message field of a chat. It follows typing a little behind. */
export const hasUnsent = (key: string) => typedIn().has(key);

loadPart(TYPED, (stored) => {
  const keys: unknown = stored ? JSON.parse(stored) : [];
  if (!Array.isArray(keys)) throw new Error("Unreadable list of chats with drafts");
  const loaded = keys.filter((key): key is string => typeof key === "string");
  if (loaded.length === 0) return;
  typedIn.update((now) => {
    if (loaded.every((key) => now.has(key))) return now;
    return new Set([...loaded, ...now]);
  });
});

loadPart(LISTED, (stored) => {
  const list: unknown = stored ? JSON.parse(stored) : [];
  if (!Array.isArray(list)) throw new Error("Unreadable list of unsent chats");
  // What was typed before the read finished wins.
  const valid = list.filter(isUnsent);
  if (valid.length === 0) return;
  unsent.update((now) => {
    const added = valid.filter((item) => !now.some((other) => other.key === item.key));
    return added.length === 0 ? now : [...now, ...added];
  });
});

export const readUnsent = () => Promise.all([readPart(TYPED), readPart(LISTED)]);

const carried = new Map<string, { files: number; contexts: number }>();
const carriedBy = (key: string) => {
  const { files = 0, contexts = 0 } = carried.get(key) ?? untracked(unsent).find((item) => item.key === key) ?? {};
  return { files, contexts };
};

/** A message of only pictures or a comment on code is unsent too: whoever keeps those says how many. */
export function draftCarries(key: string, what: "files" | "contexts", count: number) {
  const now = carriedBy(key);
  if (now[what] === count) return;
  carried.set(key, { ...now, [what]: count });
  // Its text decides what the list shows of it.
  void Promise.all([readDraft(key), readUnsent()]).then(() => list([key]), () => {});
}

function list(keys: readonly string[], arrived = false) {
  const before = untracked(unsent);
  const typedBefore = untracked(typedIn);
  let next = before;
  let typed = typedBefore;
  for (const key of keys) {
    const { files, contexts } = carriedBy(key);
    const things = files + contexts;
    if (!things) carried.delete(key);
    if (!key.startsWith(NEW)) {
      const has = things > 0 || untracked(entry(key)).trim() !== "";
      if (has !== typed.has(key)) typed = new Set(has ? [...typed, key] : [...typed].filter((other) => other !== key));
      continue;
    }
    const text = (untracked(entry(key)).trim().split("\n", 1)[0] ?? "").slice(0, PREVIEW);
    const known = next.find((item) => item.key === key);
    const preview = text || (things > 0 ? `${things} attachment${things === 1 ? "" : "s"}` : known?.tools ? "Tabs and terminals" : "");
    if (known?.incoming && !arrived) continue;
    if ((!known && !preview) || (!known?.incoming && known?.preview === preview && known.files === files && known.contexts === contexts)) continue;
    if (!preview) next = next.filter((item) => item.key !== key);
    else if (known) next = next.map((item) => (item === known ? { key, preview, startedAt: item.startedAt, files, contexts, tools: item.tools } : item));
    else next = [{ key, preview, startedAt: Date.now(), files, contexts }, ...next];
  }
  if (typed !== typedBefore) {
    typedIn.set(typed);
    writePart(TYPED, () => JSON.stringify([...untracked(typedIn)]));
  }
  if (next !== before) keepListed(next);
}

function keepListed(next: readonly UnsentChat[]) {
  unsent.set(next);
  writePart(LISTED, () => JSON.stringify(untracked(unsent)));
}

const unsaved = new Map<string, Signal<string>>();
// An empty edit of a waiting message (for example one with just a picture) is
// different from having no edit and starting with the text from the server.
const keepEmpty = new WeakSet<Signal<string>>();
let timer: number | null = null;

function schedule(key: string, cell: Signal<string>) {
  unsaved.set(key, cell);
  timer ??= setTimeout(() => void flushDrafts(), DELAY);
}

export async function flushDrafts() {
  do {
    if (timer !== null) clearTimeout(timer);
    timer = null;
    const keys = [...unsaved.keys()];
    for (const [key, cell] of unsaved) writePart(PREFIX + key, () => untracked(cell) || (keepEmpty.has(cell) ? "" : null));
    unsaved.clear();
    if (keys.length) list(keys);
    if (!(await flushParts())) return false;
  } while (unsaved.size);
  return true;
}

/** Recover older text without replacing what was typed while it was being read. */
export function restoreDraft(key: string, text: string) {
  const now = untracked(entry(key));
  if (text && text !== now.trim() && text !== now && !now.startsWith(text + "\n\n")) setDraft(key, now ? text + "\n\n" + now : text);
}

const { entry, read: draft, loaded: readDraft } = draftValues(PREFIX, "", (key, made, stored) => {
  if (stored === "") keepEmpty.add(made);
  if (untracked(made)) restoreDraft(key, stored);
  else made.set(stored);
});

export { draft, readDraft, entry as draftCell };

/** After reading the slot, seed only a new edit. Its contexts follow the same choice. */
export function beginDraftEdit(key: string, original: string) {
  const cell = entry(key);
  const fresh = !keepEmpty.has(cell) && !untracked(cell);
  keepEmpty.add(cell);
  if (fresh) {
    if (original) setDraft(key, original);
    else schedule(key, cell);
  }
  return fresh;
}

export function endDraftEdit(key: string) {
  const cell = entry(key);
  keepEmpty.delete(cell);
  if (untracked(cell)) setDraft(key, "");
  else schedule(key, cell);
}

/** A random set-aside key must be recoverable even if the app stops inside handOver. */
export function reserveDraft(from: string, to: string, tools = false) {
  const all = untracked(unsent);
  if (!to.startsWith(NEW) || all.some((item) => item.key === to)) return false;
  const source = all.find((item) => item.key === from);
  const slot = { key: to, startedAt: source?.startedAt ?? Date.now(), preview: "", incoming: true, tools: tools || undefined };
  keepListed(source ? all.flatMap((item) => item === source ? [slot, item] : [item]) : [slot, ...all]);
  return true;
}

export function releaseDraftTools(key: string) {
  const all = untracked(unsent);
  if (all.some((item) => item.key === key && item.tools)) {
    keepListed(all.map((item) => item.key === key ? { ...item, tools: undefined } : item));
    list([key]);
  }
}

export function settleDraft(key: string, files: number) {
  if (!untracked(interruptedMoves).includes(key)) return;
  carried.set(key, { ...carriedBy(key), files });
  list([key], true);
}

/** Copy first. Only the caller who has saved the destination may retire the source. */
export function copyDraft(from: string, to: string, files: number) {
  const all = untracked(unsent);
  const listed = all.find((item) => item.key === from);
  // It keeps its place in the list.
  if (listed && to.startsWith(NEW) && !all.some((item) => item.key === to)) keepListed(all.flatMap((item) => item === listed ? [{ ...item, key: to }, item] : [item]));
  const [left, there] = [carriedBy(from), carriedBy(to)];
  carried.set(to, { ...there, files });
  carried.set(from, { ...left, files: 0 });
  const text = untracked(() => draft(from));
  const previous = untracked(() => draft(to));
  if (text && previous !== text && !previous.endsWith("\n\n" + text)) setDraft(to, previous ? previous + "\n\n" + text : text);
  list([to], true);
  return () => {
    if (listed?.tools) releaseDraftTools(from);
    if (text === untracked(() => draft(from))) setDraft(from, "");
    list([from, to]);
  };
}

const edits = signal(0);
/** Goes up with every change of a draft since the start. */
export const draftEdits = () => edits();

export function setDraft(key: string, text: string) {
  const value = entry(key);
  const before = untracked(value);
  if (before === text) return;
  editPart(value, text);
  edits.update((count) => count + 1);
  // A chat enters and leaves the list at once.
  if (!before.trim() || !text.trim()) list([key]);
  schedule(key, value);
}
