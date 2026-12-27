// Messages that are not sent, each as a whole: text, comments, files, the group, and what was chosen for a new chat.
// A project shows one new chat. Starting another sets that one aside at a place of its own ("project#id"), and opening
// it from the list swaps the two, so the composer and the panels know only one new chat per project.
import { batch, effect, untracked } from "nsh";
import { Composer } from "vanish-native";
import type { ChatRef } from "./client";
import { clearContexts, contextId, draftKey, moveContexts, offerFiles, readContexts, takeOfferedFiles } from "./contexts";
import { draftGroup, setDraftGroup } from "./draft-group";
import { discardedDrafts, draftCarries, moveDraft, readDraft, setDraft, unsentChats } from "./drafts";
import { clearWorkspaceChoice, setWorkspaceChoice, workspaceChoice, type WorkspaceChoice } from "./git";
import { navigate, replace } from "./navigation";
import { moveNewChatId } from "./new-chat";
import { focusRegion } from "./regions";

/** A chat, or the new chat of a project. */
interface Place {
  chat: ChatRef | null;
  server: string;
  projectId: string | null;
}
type NewChat = Omit<Place, "chat">;

interface Files {
  /** They go to another place, with what was chosen for a new chat. */
  move(from: Place, to: Place): void;
  drop(at: Place): void;
}
const inRust = ({ chat, server, projectId }: Place) => (chat ? { server: chat.server, thread: chat.thread } : { server, project: projectId ?? undefined });
let files: Files = { move: (from, to) => Composer.handOver(inRust(from), inRust(to)), drop: (at) => Composer.dropFiles(inRust(at)) };
/** For invented data, which has no files in Rust. */
export const provideDraftFiles = (own: Files) => {
  files = own;
};

/** The place with this draft key. */
function placeOf(key: string): Place {
  const isNew = key.startsWith("new/");
  const [server = "", ...rest] = (isNew ? key.slice("new/".length) : key).split("/");
  const id = rest.join("/");
  return isNew ? { chat: null, server, projectId: id || null } : { chat: { server, thread: id }, server, projectId: null };
}

/** The server and the project of a new chat, also of one that is set aside. */
export function projectOfDraft(key: string): NewChat {
  const { server, projectId } = placeOf(key);
  return { server, projectId: projectId?.split("#", 1)[0] || null };
}

/** All of a message goes to another place, under what is there already. With a new chat go the terminals and panels
 *  that are open beside it. */
async function moveMessage(from: Place, to: Place, what: "message" | "chat") {
  const [a, b] = [draftKey(from), draftKey(to)];
  if (a === b) return;
  await Promise.all([a, b].flatMap((key): Promise<unknown>[] => [readDraft(key), readContexts(key)]));
  batch(() => {
    files.move(from, to);
    if (what === "chat" && from.server === to.server) moveNewChatId(from.server, from.projectId, to.projectId);
    moveContexts(a, b);
    moveDraft(a, b);
    const offered = untracked(() => takeOfferedFiles(a));
    if (offered) offerFiles(b, offered.files, offered.send);
    const group = untracked(() => draftGroup(a));
    if (group) setDraftGroup(b, group);
    setDraftGroup(a, null);
  });
}

const isUnsent = (key: string) => untracked(unsentChats).some((chat) => chat.key === key);
const newIn = ({ server, projectId }: NewChat): Place => ({ chat: null, server, projectId });
const besideOf = ({ server, projectId }: NewChat): Place => newIn({ server, projectId: `${projectId ?? ""}#${contextId()}` });

/** The folder and branch chosen for those that are set aside. */
const workspaces = new Map<string, WorkspaceChoice>();

/** Where an unsent new chat will work: a worktree that is there, a new one, or neither for the project's own folder. */
export function placeOfDraft(key: string): { worktree: string | null; newWorktree: boolean } {
  const { server, projectId } = projectOfDraft(key);
  const choice = workspaces.get(key) ?? (key === draftKey(newIn({ server, projectId })) ? workspaceChoice(server, projectId) : null);
  return { worktree: choice?.worktreePath ?? null, newWorktree: choice?.mode === "worktree" && !choice.worktreePath };
}

async function setAside(at: NewChat) {
  if (!isUnsent(draftKey(newIn(at)))) return;
  const beside = besideOf(at);
  workspaces.set(draftKey(beside), untracked(() => workspaceChoice(at.server, at.projectId)));
  await moveMessage(newIn(at), beside, "chat");
  clearWorkspaceChoice(at.server, at.projectId);
}

// One after the other: a second press must not take apart what the first one is putting together.
let last: Promise<void> = Promise.resolve();
const inTurn = (work: () => Promise<void>) => (last = last.then(work).catch((error) => console.warn("a new chat could not be shown", error)));

function show({ server, projectId }: NewChat) {
  navigate({ name: "draft", server, projectId });
  focusRegion("composer");
}

/** An empty new chat in a project. What was being written for it stays in the list. `prepare` sets up the new one. */
export const startNewChat = (at: NewChat, prepare?: () => void) =>
  inTurn(async () => {
    await setAside(at);
    batch(() => {
      prepare?.();
      show(at);
    });
  });

/** What is being written goes to another project. */
export const moveNewChat = (from: NewChat, to: NewChat) =>
  inTurn(async () => {
    await setAside(to);
    await moveMessage(newIn(from), newIn(to), "chat");
    replace({ name: "draft", server: to.server, projectId: to.projectId });
  });

/** Goes on with an unsent chat of the list. */
export const openUnsent = (key: string) =>
  inTurn(async () => {
    const project = projectOfDraft(key);
    if (key !== draftKey(newIn(project)) && isUnsent(key)) {
      await setAside(project);
      const workspace = workspaces.get(key);
      workspaces.delete(key);
      if (workspace) setWorkspaceChoice(project.server, project.projectId, workspace);
      await moveMessage(placeOf(key), newIn(project), "chat");
    }
    show(project);
  });

/** Those of this run: they can still come back. */
const discardedNow = new Set<string>();

async function forget(key: string) {
  discardedNow.add(key);
  await Promise.all([readDraft(key), readContexts(key)]);
  files.drop(placeOf(key));
  draftCarries(key, "files", 0);
  clearContexts(key);
  setDraftGroup(key, null);
  setDraft(key, "");
}

/** Takes a message out of sight. It can come back until it is forgotten. */
export async function discardMessage(key: string) {
  const from = placeOf(key);
  const away: Place = { chat: null, server: from.server, projectId: `#discarded-${contextId()}` };
  const awayKey = draftKey(away);
  discardedNow.add(awayKey);
  await moveMessage(from, away, "message");
  return {
    async back() {
      const [text, contexts] = await Promise.all([readDraft(key), readContexts(key)]);
      if (text.trim() || contexts.length > 0) throw new Error("The draft has new content.");
      await moveMessage(away, from, "message");
    },
    forget: () => void forget(awayKey),
  };
}

/** Forgets what was discarded shortly before the app ended, while the caller lives. */
export function useDiscarded() {
  effect(() => {
    for (const key of discardedDrafts()) if (!discardedNow.has(key)) void untracked(() => forget(key));
  });
}
