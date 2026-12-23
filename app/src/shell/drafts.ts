// What is being typed in each composer, saved as it is typed so it outlives a crash.
import { signal, Storage, untracked, type Signal } from "nsh";

const PREFIX = "vanish.draft.";
// Typing is saved this long after its first unsaved change, at the latest.
const DELAY = 250;

const drafts = new Map<string, Signal<string>>();
const unsaved = new Set<string>();
let timer: number | null = null;

async function save() {
  if (timer !== null) clearTimeout(timer);
  timer = null;
  const keys = [...unsaved];
  unsaved.clear();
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
  if (untracked(value) === text) return;
  value.set(text);
  unsaved.add(key);
  timer ??= setTimeout(() => void save(), DELAY);
}
