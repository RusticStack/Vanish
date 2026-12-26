// What is being typed in each composer, saved as it is typed so it outlives a crash.
import { computed, signal, Storage, untracked, type Signal } from "nsh";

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
}

const NEW = "new/";
const LISTED = "vanish.unsent-chats";
const PREVIEW = 160;

const unsent = signal<readonly UnsentChat[]>([]);

const DISCARDED = "/#discarded-";
const isDiscarded = ({ key }: UnsentChat) => key.includes(DISCARDED);

/** New chats with text or something attached, newest first. It follows typing a little behind, so a list that shows
 *  them is not redrawn at every key. */
export const unsentChats = computed(() => unsent().filter((item) => !isDiscarded(item)));
/** The keys of those that wait to be forgotten. */
export const discardedDrafts = () => unsent().filter(isDiscarded).map((item) => item.key);

const isUnsent = (item: unknown): item is UnsentChat =>
  typeof item === "object" && item !== null &&
  typeof (item as UnsentChat).key === "string" &&
  typeof (item as UnsentChat).preview === "string" &&
  typeof (item as UnsentChat).startedAt === "number";

const TYPED = "vanish.chats-with-text";
const typedIn = signal<ReadonlySet<string>>(new Set());

/** Something unsent stands in the message field of a chat. It follows typing a little behind. */
export const hasUnsent = (key: string) => typedIn().has(key);

void Storage.getItem(TYPED)
  .then((stored) => {
    const keys: unknown = stored ? JSON.parse(stored) : [];
    if (!Array.isArray(keys)) return;
    const loaded = keys.filter((key): key is string => typeof key === "string");
    if (loaded.length === 0) return;
    typedIn.update((now) => {
      if (loaded.every((key) => now.has(key))) return now;
      return new Set([...loaded, ...now]);
    });
  })
  .catch((error) => console.warn("the chats with unsent text could not be read", error));

void Storage.getItem(LISTED)
  .then((stored) => {
    const list: unknown = stored ? JSON.parse(stored) : [];
    if (!Array.isArray(list)) return;
    // What was typed before the read finished wins.
    const valid = list.filter(isUnsent);
    if (valid.length === 0) return;
    unsent.update((now) => {
      const added = valid.filter((item) => !now.some((other) => other.key === item.key));
      return added.length === 0 ? now : [...now, ...added];
    });
  })
  .catch((error) => console.warn("the unsent chats could not be read", error));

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
  void readDraft(key).then(() => list([key]));
}

function list(keys: readonly string[]) {
  const before = untracked(unsent);
  const typedBefore = untracked(typedIn);
  let next = before;
  let typed = typedBefore;
  for (const key of keys) {
    const { files, contexts } = carriedBy(key);
    const things = files + contexts;
    if (!key.startsWith(NEW)) {
      const has = things > 0 || untracked(entry(key)).trim() !== "";
      if (has !== typed.has(key)) typed = new Set(has ? [...typed, key] : [...typed].filter((other) => other !== key));
      continue;
    }
    const text = (untracked(entry(key)).trim().split("\n", 1)[0] ?? "").slice(0, PREVIEW);
    const preview = text || (things > 0 ? `${things} attachment${things === 1 ? "" : "s"}` : "");
    const known = next.find((item) => item.key === key);
    if ((!known && !preview) || (known?.preview === preview && known.files === files && known.contexts === contexts)) continue;
    if (!preview) next = next.filter((item) => item.key !== key);
    else if (known) next = next.map((item) => (item === known ? { ...item, preview, files, contexts } : item));
    else next = [{ key, preview, startedAt: Date.now(), files, contexts }, ...next];
  }
  if (typed !== typedBefore) {
    typedIn.set(typed);
    void Storage.setItem(TYPED, JSON.stringify([...typed])).catch((error) => console.warn("the chats with unsent text could not be saved", error));
  }
  if (next !== before) keepListed(next);
}

function keepListed(next: readonly UnsentChat[]) {
  unsent.set(next);
  void Storage.setItem(LISTED, JSON.stringify(next)).catch((error) => console.warn("the unsent chats could not be saved", error));
}

const drafts = new Map<string, Signal<string>>();
const reads = new Map<string, Promise<void>>();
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

/** Writes what is not yet written. */
export const flushDrafts = save;

function entry(key: string) {
  let draft = drafts.get(key);
  if (draft) return draft;
  const made = signal("");
  drafts.set(key, (draft = made));
  reads.set(
    key,
    Storage.getItem(PREFIX + key)
      .then((stored) => {
        // Typing that started before the read finished wins.
        if (stored && !untracked(made) && !unsaved.has(key)) made.set(stored);
      })
      .catch((error) => console.warn("a draft could not be read", error)),
  );
  return draft;
}

/** The draft under a key, also one that nothing has shown since the start. */
export async function readDraft(key: string) {
  const draft = entry(key);
  await reads.get(key);
  return untracked(draft);
}

/** The draft under a key (a chat, or a project's new chat). Reactive. */
export const draft = (key: string) => entry(key)();

/** What is typed goes to another key, under what is there already. */
export function moveDraft(from: string, to: string) {
  if (from === to) return;
  const all = untracked(unsent);
  const listed = all.find((item) => item.key === from);
  // It keeps its place in the list.
  if (listed && to.startsWith(NEW) && !all.some((item) => item.key === to)) keepListed(all.map((item) => (item === listed ? { ...item, key: to } : item)));
  const [left, there] = [carriedBy(from), carriedBy(to)];
  carried.set(to, { ...there, files: there.files + left.files });
  carried.set(from, { ...left, files: 0 });
  const text = untracked(() => draft(from));
  if (text) {
    setDraft(to, [untracked(() => draft(to)).trimEnd(), text].filter(Boolean).join("\n\n"));
    setDraft(from, "");
  }
  list([from, to]);
}

const edits = signal(0);
/** Goes up with every change of a draft since the start. */
export const draftEdits = () => edits();

export function setDraft(key: string, text: string) {
  const value = entry(key);
  const before = untracked(value);
  if (before === text) return;
  value.set(text);
  edits.update((count) => count + 1);
  // A chat enters and leaves the list at once.
  if (!before.trim() || !text.trim()) list([key]);
  unsaved.add(key);
  timer ??= setTimeout(() => void save(), DELAY);
}
