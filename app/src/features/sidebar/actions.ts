// What a click, a menu line, a shortcut or a drop does to threads, with its question before
// and its way back after.
import { signal, untracked } from "nsh";
import { chatKey, client, confirm, currentChat, navigate, setting, type ChatRef } from "../../shell/api";
import { toast } from "../../ui";
import { sidebarData, type Action } from "./data";
import { clearSelection, scoped } from "./state";

type Verb = Action["do"];

const failures: Partial<Record<Verb, string>> = {
  pin: "Failed to pin thread",
  unpin: "Failed to unpin thread",
  settle: "Failed to settle thread",
  unsettle: "Failed to un-settle thread",
  snooze: "Failed to snooze thread",
  wake: "Failed to wake thread",
  rename: "Failed to rename thread",
  retitle: "Failed to regenerate title",
  archive: "Failed to archive thread",
  unarchive: "Failed to unarchive thread",
  delete: "Failed to delete thread",
  group: "Failed to update the thread group",
  ungroup: "Failed to update the thread group",
};

/** The threads leave the part of the list one works in. */
const parks = new Set<Verb>(["settle", "snooze", "archive", "delete"]);

export interface Undo {
  words: string;
  chats: readonly ChatRef[];
  back: Action;
}

const undoable: Partial<Record<Verb, { word: string; back: Action }>> = {
  settle: { word: "Settled", back: { do: "unsettle" } },
  snooze: { word: "Snoozed", back: { do: "wake" } },
  unpin: { word: "Unpinned", back: { do: "pin" } },
  archive: { word: "Archived", back: { do: "unarchive" } },
};

const UNDO_FOR = 10_000;
export const lastUndo = signal<Undo | null>(null);
let undoTimer: number | null = null;

function offerUndo(undo: Undo | null) {
  if (undoTimer !== null) clearTimeout(undoTimer);
  undoTimer = undo ? setTimeout(() => lastUndo.set(null), UNDO_FOR) : null;
  lastUndo.set(undo);
}

async function agreed(chats: readonly ChatRef[], verb: Verb): Promise<boolean> {
  const count = chats.length;
  const named = () => `"${untracked(() => sidebarData().menu(chats).title)}"`;
  if (verb === "delete" && (setting("confirmThreadDelete") || count > 1)) {
    return confirm({
      title: count > 1 ? `Delete ${count} threads?` : `Delete thread ${named()}?`,
      description: `This permanently clears conversation history for ${count > 1 ? "these threads" : "this thread"}.`,
      confirmLabel: "Delete",
      destructive: true,
    });
  }
  if (verb === "archive" && setting("confirmThreadArchive")) {
    return confirm({ title: count > 1 ? `Archive ${count} threads?` : `Archive thread ${named()}?`, confirmLabel: "Archive" });
  }
  if (verb === "unpin" && setting("confirmThreadUnpin")) {
    return confirm({ title: count > 1 ? `Unpin ${count} threads?` : `Unpin thread ${named()}?`, confirmLabel: "Unpin" });
  }
  return true;
}

export async function act(chats: readonly ChatRef[], action: Action, quiet = false) {
  if (chats.length === 0 || !(await agreed(chats, action.do))) return;
  const open = untracked(currentChat);
  const leaves = parks.has(action.do) && open !== null && chats.some((chat) => chatKey(chat) === chatKey(open));
  const next = leaves ? untracked(() => sidebarData().next(chats)) : null;
  const done = sidebarData().run(chats, action);
  clearSelection();
  if (leaves) {
    if (next) navigate({ name: "chat", chat: next });
    else newThread();
  }
  const way = undoable[action.do];
  if (way && !quiet) offerUndo({ words: chats.length > 1 ? `${way.word} ${chats.length}` : way.word, chats, back: way.back });
  try {
    await done;
  } catch (error) {
    if (way && !quiet) offerUndo(null);
    toast({ type: "error", title: failures[action.do] ?? "The change was not saved", description: error instanceof Error ? error.message : String(error) });
  }
}

export function undo() {
  const last = untracked(lastUndo);
  if (!last) return;
  offerUndo(null);
  void act(last.chats, last.back, true);
}

export function openThread(chat: ChatRef) {
  clearSelection();
  navigate({ name: "chat", chat });
  client().markRead(chat);
}

/** A new chat where the user is: the one project shown, else the open chat's, else the first. */
export function newThread() {
  const only = untracked(scoped);
  const open = untracked(currentChat);
  const threads = untracked(() => client().threads());
  const from = open ? threads.find((item) => item.server === open.server && item.id === open.thread) : null;
  const member = only.length === 1 ? only[0]!.members[0] : null;
  if (member) return navigate({ name: "draft", server: member.server, projectId: member.id });
  if (from) return navigate({ name: "draft", server: from.server, projectId: from.projectId });
  navigate({ name: "home" });
}
