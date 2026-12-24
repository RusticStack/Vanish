// What is being typed in each composer, saved as it is typed so it outlives a crash.
import { signal, Storage, untracked, type Signal } from "nsh";

const PREFIX = "vanish.draft.";
// Typing is saved this long after its first unsaved change, at the latest.
const DELAY = 250;

/** A new chat with text that is not sent. */
export interface UnsentChat {
  /** Its draft key. */
  key: string;
  /** The first line, cut. */
  preview: string;
  /** When its first text was typed. */
  startedAt: number;
}

const NEW = "new/";
const LISTED = "vanish.unsent-chats";
const PREVIEW = 160;

const unsent = signal<readonly UnsentChat[]>([]);

/** New chats with text, newest first. It follows typing a little behind, so a list that shows
 *  them is not redrawn at every key. */
export const unsentChats = () => unsent();

const isUnsent = (item: unknown): item is UnsentChat =>
  typeof item === "object" && item !== null &&
  typeof (item as UnsentChat).key === "string" &&
  typeof (item as UnsentChat).preview === "string" &&
  typeof (item as UnsentChat).startedAt === "number";

void Storage.getItem(LISTED)
  .then((stored) => {
    const list: unknown = stored ? JSON.parse(stored) : [];
    if (!Array.isArray(list)) return;
    // What was typed before the read finished wins.
    unsent.update((now) => [...now, ...list.filter(isUnsent).filter((item) => !now.some((other) => other.key === item.key))]);
  })
  .catch((error) => console.warn("the unsent chats could not be read", error));

function list(keys: readonly string[]) {
  const before = untracked(unsent);
  let next = before;
  for (const key of keys) {
    if (!key.startsWith(NEW)) continue;
    const preview = (untracked(drafts.get(key)!).trim().split("\n", 1)[0] ?? "").slice(0, PREVIEW);
    const known = next.find((item) => item.key === key);
    if (known?.preview === preview || (!known && !preview)) continue;
    if (!preview) next = next.filter((item) => item.key !== key);
    else if (known) next = next.map((item) => (item === known ? { ...item, preview } : item));
    else next = [{ key, preview, startedAt: Date.now() }, ...next];
  }
  if (next === before) return;
  unsent.set(next);
  void Storage.setItem(LISTED, JSON.stringify(next)).catch((error) => console.warn("the unsent chats could not be saved", error));
}

const drafts = new Map<string, Signal<string>>();
const unsaved = new Set<string>();
let timer: number | null = null;

async function save() {
  if (timer !== null) clearTimeout(timer);
  timer = null;
  const keys = [...unsaved];
  unsaved.clear();
  list(keys);
  await Promise.all(
    keys.map((key) => {
      const text = untracked(drafts.get(key)!);
      return text ? Storage.setItem(PREFIX + key, text) : Storage.removeItem(PREFIX + key);
    }),
  ).catch((error) => console.warn("a draft could not be saved", error));
}

/** Writes what is not yet written: before the app quits. */
export const flushDrafts = save;

function entry(key: string) {
  let draft = drafts.get(key);
  if (draft) return draft;
  const made = signal("");
  drafts.set(key, (draft = made));
  void Storage.getItem(PREFIX + key).then((stored) => {
    // Typing that started before the read finished wins.
    if (stored && !untracked(made) && !unsaved.has(key)) made.set(stored);
  });
  return draft;
}

/** The draft under a key (a chat, or a project's new chat). Reactive. */
export const draft = (key: string) => entry(key)();

/** What is typed goes to another key, under what is there already. */
export function moveDraft(from: string, to: string) {
  const text = untracked(() => draft(from));
  if (!text || from === to) return;
  setDraft(to, [untracked(() => draft(to)).trimEnd(), text].filter(Boolean).join("\n\n"));
  setDraft(from, "");
}

export function setDraft(key: string, text: string) {
  const value = entry(key);
  const before = untracked(value);
  if (before === text) return;
  value.set(text);
  // A chat enters and leaves the list at once.
  if (!before.trim() || !text.trim()) list([key]);
  unsaved.add(key);
  timer ??= setTimeout(() => void save(), DELAY);
}
