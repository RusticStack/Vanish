// What a click, a menu line, a shortcut or a drop does to threads, with its question before
// and its way back after.
import { untracked } from "nsh";
import { chatKey, client, confirm, currentChat, findProject, findThread, localKey, navigate, route, setting, type ChatRef } from "../../shell/api";
import { askedToFind } from "../../shell/find";
import { askAboutWorktree, setWorkspaceChoice, type WorkspaceChoice } from "../../shell/git";
import { openPalette } from "../../shell/Palette";
import { discardMessage, openUnsent, startNewChat } from "../../shell/unsent";
import { onePage, toast } from "../../ui";
import { sidebarData, type Action, type ProjectEntry, type SearchHit, type Verb } from "./data";
import { rowsWillMove } from "./motion";
import { clearSelection, scoped } from "./state";
import { forgetUndo, newStep, offerUndo, withdrawUndo, type Past } from "./undo";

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
  autoSettle: "Failed to update auto-settle",
  neverSettle: "Failed to update auto-settle",
};

/** The threads leave the part of the list one works in. */
const parks = new Set<Verb>(["settle", "snooze", "archive", "delete"]);

/** What can be taken back, in the words of the notice. */
const undoable: Partial<Record<Verb, Past>> = { settle: "Settled", snooze: "Snoozed", unpin: "Unpinned", archive: "Archived" };
/** These end the watching of pull requests, until the thread comes back. */
const unwatches = new Set<Verb>(["settle", "archive"]);
/** These change where a thread stands, so an older undo of it is out of date. */
const places = new Set<Verb>(["pin", "unpin", "settle", "unsettle", "snooze", "wake", "archive", "unarchive", "delete"]);

export async function agreed(chats: ChatRef[], verb: Verb): Promise<boolean> {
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

/** Sends what changes the list. The open chat moves on when it leaves, and the way back is offered. */
export async function carryOut(chats: readonly ChatRef[], verb: Verb | null, send: (step: number) => Promise<void>, failure = verb && failures[verb]): Promise<boolean> {
  const step = newStep();
  const keys = new Set(chats.map(chatKey));
  const open = untracked(currentChat);
  const leaves = verb !== null && parks.has(verb) && open !== null && keys.has(chatKey(open));
  const next = leaves ? untracked(() => sidebarData().next([...chats])) : null;
  const unwatched = verb !== null && unwatches.has(verb) && (untracked(() => sidebarData().menu([...chats]))?.watching ?? 0) > 0;
  rowsWillMove();
  const done = send(step);
  if (leaves) {
    // On a phone the list is what a chat was opened from.
    if (onePage()) navigate({ name: "home" });
    else if (next) navigate({ name: "chat", chat: next });
    else newThread();
  }
  if (verb && places.has(verb)) forgetUndo(keys);
  const past = verb && undoable[verb];
  if (past) offerUndo({ id: step, past, keys, unwatched, back: (keys) => sidebarData().undo(step, chats.filter((chat) => keys.has(chatKey(chat)))) });
  try {
    await done;
    return true;
  } catch (error) {
    withdrawUndo(step);
    toast({ type: "error", title: failure ?? "The change was not saved", description: words(error) });
    return false;
  }
}

export async function act(chats: ChatRef[], action: Action) {
  if (chats.length === 0 || !(await agreed(chats, action.verb))) return;
  const cleanups: (() => Promise<void>)[] = [];
  if (action.verb === "delete") {
    for (const chat of chats) {
      const cleanUp = await askAboutWorktree(chat);
      if (!cleanUp) return;
      cleanups.push(cleanUp);
    }
  }
  const done = carryOut(chats, action.verb, (step) => sidebarData().run(chats, action, step));
  clearSelection();
  if (!(await done)) return;
  for (const cleanUp of cleanups) await cleanUp();
}

/** Throws an unsent message away, with a way back. */
export async function discardDraft(key: string) {
  rowsWillMove();
  const { back, forget } = await discardMessage(key);
  offerUndo({ id: newStep(), past: "Discarded", keys: new Set([key]), back, over: forget });
}

export function openThread(chat: ChatRef) {
  clearSelection();
  navigate({ name: "chat", chat });
  client().markRead(chat);
}

/** Reading a project never starts its provider. An empty project opens a blank draft. */
export function openProject(project: ProjectEntry) {
  const last = sidebarData().latest(project.key);
  if (last) openThread(last);
  else startIn(project);
}

/** A thread the search found: by one of its messages it opens at that message, with find on the same words. */
export function openHit(hit: SearchHit) {
  const chat = { server: hit.server, thread: hit.thread };
  openThread(chat);
  if (hit.find) askedToFind.set({ chat, query: hit.find, message: hit.message });
}

export function openDraft(key: string) {
  clearSelection();
  void openUnsent(key);
}

/** The project of the chat or the new chat on screen, else the first. */
function projectInUse(): { server: string; projectId: string | null } | null {
  const at = untracked(route);
  if (at.name === "draft") return at;
  const chat = untracked(currentChat);
  const thread = chat && untracked(() => findThread(chat));
  // A chat without a project has the id of one that the list does not know.
  if (thread) return { server: thread.server, projectId: untracked(() => findProject(thread.server, thread.projectId ?? null))?.id ?? null };
  const first = untracked(() => client().projects()[0]);
  return first ? { server: first.server, projectId: first.id } : null;
}

/** An empty new chat; one that is being written stays in the list. `prepare` sets up the new one. */
export function startThread(server: string, projectId: string | null, prepare?: () => void) {
  clearSelection();
  void startNewChat({ server, projectId }, prepare);
}

/** A new chat that will work there. */
export const startAt = (server: string, projectId: string | null, workspace: Partial<WorkspaceChoice>) =>
  startThread(server, projectId, () => setWorkspaceChoice(server, projectId, { branch: null, worktreePath: null, startFromOrigin: false, ...workspace }));

/** Of a project on several servers, the one in use. `mode` says where the chat works, else the project's usual place. */
export function startIn(project: ProjectEntry, mode?: WorkspaceChoice["mode"]) {
  const here = projectInUse();
  const member = project.members.find((one) => one.server === here?.server && one.id === here.projectId) ?? project.members[0];
  if (!member) return;
  if (mode) startAt(member.server, member.id, { mode });
  else startThread(member.server, member.id);
}

/** A new chat in the one project there is or that is shown; with several the palette asks. */
export function newThreadIn() {
  const chosen = untracked(scoped);
  const all = untracked(() => sidebarData().projects());
  const only = chosen.length === 1 ? chosen[0] : all.length === 1 ? all[0] : undefined;
  if (only) startIn(only);
  else if (all.length === 0) newThread();
  else openPalette("new-thread");
}

/** A new chat where the user is: the one project shown, else the one in use, else the first. */
export function newThread() {
  const only = untracked(scoped);
  if (only.length === 1) return startIn(only[0]!);
  const here = projectInUse();
  if (here) return startThread(here.server, here.projectId);
  // The first screen of a phone is the list itself, not a new chat.
  if (onePage()) return startThread(untracked(() => client().connections()[0]?.server) ?? localKey(), null);
  navigate({ name: "home" });
}
