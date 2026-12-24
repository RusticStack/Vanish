// What the diff panel remembers: per chat what it compares, per device how it looks.
import { signal, Storage, untracked } from "nsh";
import { chatKey, type ChatRef } from "../../shell/api";

/** Which changes the diff panel shows. */
export type DiffScope =
  | { kind: "changes" }
  | { kind: "uncommitted" }
  | { kind: "latest-turn" }
  | { kind: "turn"; turn: number }
  | { kind: "commit"; sha: string }
  | { kind: "tool-call"; item: string };

export interface Choice {
  scope: DiffScope;
  /** The branch to compare with. Null: the server finds it. */
  base: string | null;
  /** The repository inside the folder. Null: the folder's own, or all of a turn. */
  repository: string | null;
}

/** What a new chat shows first: the scope chosen last that is not about one turn or commit. */
type DefaultScope = "changes" | "uncommitted" | "latest-turn";

interface Stored {
  scope: DefaultScope;
  hideTests: boolean;
  tree: boolean;
  treeWidth: number;
  chats: Record<string, Choice>;
}

export const TREE = { min: 160, start: 256, max: 560 };
const KEY = "vanish.diff";
const LIMIT = 200;
const initial: Stored = { scope: "changes", hideTests: false, tree: false, treeWidth: TREE.start, chats: {} };
const stored = signal(initial);

const read = Storage.getItem(KEY)
  .then((text) => {
    if (!text) return;
    const value: unknown = JSON.parse(text);
    if (typeof value === "object" && value !== null) stored.set({ ...initial, ...(value as Partial<Stored>), ...changedEarly });
  })
  .catch((error) => console.warn("what the diff panel showed could not be read", error));
let changedEarly: Partial<Stored> = {};

function store(change: Partial<Stored>) {
  changedEarly = { ...changedEarly, ...change };
  stored.update((now) => ({ ...now, ...change }));
  void read.then(() => Storage.setItem(KEY, JSON.stringify(untracked(stored)))).catch((error) => console.warn("what the diff panel shows could not be saved", error));
}

export const hideTests = () => stored().hideTests;
export const setHideTests = (hide: boolean) => store({ hideTests: hide });
export const treeOpen = () => stored().tree;
export const setTreeOpen = (open: boolean) => store({ tree: open });
export const treeWidth = () => stored().treeWidth;
export const setTreeWidth = (width: number) => store({ treeWidth: Math.round(Math.min(TREE.max, Math.max(TREE.min, width))) });

const keyOf = (chat: ChatRef | null) => (chat ? chatKey(chat) : "");

export const choice = (chat: ChatRef | null): Choice => stored().chats[keyOf(chat)] ?? { scope: { kind: stored().scope }, base: null, repository: null };

export function choose(chat: ChatRef | null, change: Partial<Choice>) {
  const chats = { ...untracked(stored).chats };
  const next = { ...untracked(() => choice(chat)), ...change };
  delete chats[keyOf(chat)];
  chats[keyOf(chat)] = next;
  const keys = Object.keys(chats);
  if (keys.length > LIMIT) delete chats[keys[0]!];
  const kind = change.scope?.kind;
  store({ chats, ...(kind === "changes" || kind === "uncommitted" || kind === "latest-turn" ? { scope: kind } : {}) });
}

/** Whitespace changes are hidden: the setting, until it is switched here. Holds for every chat while the app runs. */
export const whitespaceHidden = signal<boolean | null>(null);

/** A file that something outside the panel asked to see. */
export const wanted = signal<{ chat: string; path: string } | null>(null);
export const wantFile = (chat: ChatRef | null, path: string) => wanted.set({ chat: keyOf(chat), path });
export function takeWanted(chat: ChatRef | null): string | null {
  const now = wanted();
  if (!now || now.chat !== keyOf(chat)) return null;
  wanted.set(null);
  return now.path;
}
