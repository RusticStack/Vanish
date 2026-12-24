// What a click, a menu line, a shortcut or a drop does to threads, with its question before
// and its way back after.
import { signal, untracked } from "nsh";
import { chatKey, client, confirm, currentChat, findProject, findThread, navigate, setting, type ChatRef } from "../../shell/api";
import { askedToFind } from "../../shell/find";
import { askAboutWorktree } from "../../shell/git";
import { openPalette } from "../../shell/Palette";
import { onePage, toast } from "../../ui";
import { sidebarData, type Action, type SearchHit, type Verb } from "./data";
import { rowsWillMove } from "./motion";
import { clearSelection, scoped } from "./state";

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

/** What can be taken back, in the words of the notice. */
const undoable: Partial<Record<Verb, string>> = { settle: "Settled", snooze: "Snoozed", unpin: "Unpinned", archive: "Archived" };

const UNDO_FOR = 10_000;
/** The words of the last action while it can be taken back. */
export const lastUndo = signal<string | null>(null);
let undoTimer: number | null = null;

function offerUndo(words: string | null) {
  if (undoTimer !== null) clearTimeout(undoTimer);
  undoTimer = words ? setTimeout(() => lastUndo.set(null), UNDO_FOR) : null;
  lastUndo.set(words);
}

async function agreed(chats: ChatRef[], verb: Verb): Promise<boolean> {
  const count = chats.length;
  const named = () => `“${untracked(() => sidebarData().menu(chats)?.title ?? "")}”`;
  if (verb === "delete" && (setting("confirmThreadDelete") || count > 1)) {
    return confirm({
      title: count > 1 ? `Delete ${count} threads?` : `Delete ${named()}?`,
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

const words = (error: unknown) => (error instanceof Error ? error.message : String(error));

export async function act(chats: ChatRef[], action: Action) {
  if (chats.length === 0 || !(await agreed(chats, action.verb))) return;
  const open = untracked(currentChat);
  const leaves = parks.has(action.verb) && open !== null && chats.some((chat) => chatKey(chat) === chatKey(open));
  const next = leaves ? untracked(() => sidebarData().next(chats)) : null;
  const cleanups: (() => Promise<void>)[] = [];
  if (action.verb === "delete") for (const chat of chats) cleanups.push(await askAboutWorktree(chat));
  rowsWillMove();
  const done = sidebarData().run(chats, action);
  clearSelection();
  if (leaves) {
    // On a phone the list is what a chat was opened from.
    if (onePage()) navigate({ name: "home" });
    else if (next) navigate({ name: "chat", chat: next });
    else newThread();
  }
  const past = undoable[action.verb];
  if (past) offerUndo(chats.length > 1 ? `${past} ${chats.length}` : past);
  try {
    await done;
    for (const cleanUp of cleanups) await cleanUp();
  } catch (error) {
    if (past) offerUndo(null);
    toast({ type: "error", title: failures[action.verb] ?? "The change was not saved", description: words(error) });
  }
}

export async function undo() {
  if (untracked(lastUndo) === null) return;
  offerUndo(null);
  rowsWillMove();
  try {
    await sidebarData().undo();
  } catch (error) {
    toast({ type: "error", title: "Failed to undo", description: words(error) });
  }
}

export function openThread(chat: ChatRef) {
  clearSelection();
  navigate({ name: "chat", chat });
  client().markRead(chat);
}

/** A thread the search found: by one of its messages it opens at that message, with find on the same words. */
export function openHit(hit: SearchHit) {
  const chat = { server: hit.server, thread: hit.thread };
  openThread(chat);
  if (hit.find) askedToFind.set({ chat, query: hit.find, message: hit.message });
}

/** A new chat in the one project there is or that is shown; with several the palette asks. */
export function newThreadIn() {
  const projects = untracked(() => (scoped().length > 0 ? scoped() : sidebarData().projects()));
  const only = projects.length === 1 ? projects[0]!.members[0] : undefined;
  if (only) navigate({ name: "draft", server: only.server, projectId: only.id });
  else openPalette("new-thread");
}

/** A new chat where the user is: the one project shown, else the open chat's, else the first. */
export function newThread() {
  const only = untracked(scoped);
  const open = untracked(currentChat);
  const from = open ? untracked(() => findThread(open)) : undefined;
  const member = only.length === 1 ? only[0]!.members[0] : null;
  if (member) return navigate({ name: "draft", server: member.server, projectId: member.id });
  if (from) return navigate({ name: "draft", server: from.server, projectId: findProject(from.server, from.projectId ?? null)?.id ?? null });
  if (onePage()) {
    const first = untracked(() => client().projects()[0]);
    return navigate({ name: "draft", server: first?.server ?? untracked(() => client().connections()[0]?.server) ?? "local", projectId: first?.id ?? null });
  }
  navigate({ name: "home" });
}
