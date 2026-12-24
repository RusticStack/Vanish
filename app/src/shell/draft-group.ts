// The thread group a new chat joins once it is sent. The sidebar chooses it ("New thread in
// group"), the composer sends it along and forgets it.
import { signal, Storage, untracked } from "nsh";

export interface DraftGroup {
  id: string;
  name: string;
  icon?: { kind: "lucide" | "emoji" | "monogram"; value: string; color?: string | null } | null;
}

const KEY = "vanish.draft-groups";
type Groups = Readonly<Record<string, DraftGroup>>;
const none: Groups = {};
const groups = signal(none);

const isGroup = (value: unknown): value is DraftGroup =>
  typeof value === "object" && value !== null && typeof (value as DraftGroup).id === "string" && typeof (value as DraftGroup).name === "string";

void Storage.getItem(KEY)
  .then((text) => {
    const stored: unknown = text ? JSON.parse(text) : null;
    if (typeof stored !== "object" || stored === null || untracked(groups) !== none) return;
    groups.set(Object.fromEntries(Object.entries(stored).filter((entry): entry is [string, DraftGroup] => isGroup(entry[1]))));
  })
  .catch((error) => console.warn("the groups of new chats could not be read", error));

/** By the draft key of the new chat. Reactive. */
export const draftGroup = (key: string): DraftGroup | null => groups()[key] ?? null;

export function setDraftGroup(key: string, group: DraftGroup | null) {
  const { [key]: before, ...others } = untracked(groups);
  if (!before && !group) return;
  groups.set(group ? { ...others, [key]: group } : others);
  void Storage.setItem(KEY, JSON.stringify(untracked(groups))).catch((error) => console.warn("the groups of new chats could not be saved", error));
}
