// Messages that are not sent, each as a whole: text, comments, files, the group, and what was chosen for a new chat.
// A project shows one new chat. Starting another sets that one aside at a place of its own ("project#id"), and opening
// it from the list swaps the two, so the composer and the panels know only one new chat per project.
import { batch, effect, untracked } from "nsh";
import { Composer } from "vanish-native";
import { dismissToast, toast } from "../ui";
import type { ChatRef } from "./client";
import { clearContexts, contextCell, contextId, copyContexts, draftContexts, draftKey, offerFiles, readContexts, restoreContexts, takeOfferedFiles, type DraftContext } from "./contexts";
import { draftGroup, setDraftGroup } from "./draft-group";
import { wasEdited } from "./draft-storage";
import { copyDraft, discardedDrafts, draft, draftCarries, draftCell, flushDrafts, interruptedMoves, readDraft, readUnsent, releaseDraftTools, reserveDraft, restoreDraft, setDraft, settleDraft, unsentChats } from "./drafts";
import { choicesLoaded, clearWorkspaceChoice, hasWorkspaceChoice, setWorkspaceChoice, workspaceChoice, type WorkspaceChoice } from "./git";
import { navigate, replace } from "./navigation";
import { hasNewChatTools, moveNewChatId, retireNewChatId } from "./new-chat";
import { hasDraftPanels } from "./panels";
import { focusRegion } from "./regions";

/** A chat, or the new chat of a project. */
interface Place {
  chat: ChatRef | null;
  server: string;
  projectId: string | null;
}
type NewChat = Omit<Place, "chat">;

interface Files {
  count?(at: Place): Promise<number>;
  recover?(at: Place): ReturnType<typeof Composer.recover>;
  finishRecovery?(at: Place, id: string, unchanged: boolean): boolean;
  restored?(at: Place, id: string): Promise<void>;
  /** They go to another place, with what was chosen for a new chat. */
  move(from: Place, to: Place): number | Promise<number>;
  drop(at: Place): void;
}
const JOURNAL = "composer-journal";
const describe = (error: unknown) => error instanceof Error ? error.message : String(error);
let stopWatching: (() => void) | undefined;

function journalError(problem: string | null | undefined) {
  if (!problem) return dismissToast(JOURNAL);
  toast({
    id: JOURNAL,
    type: "error",
    title: "Could not save local draft changes",
    description: `${problem} Keep Vanish open and retry saving. This will not resend a message.`,
    actions: [{ label: "Retry", onPress: () => void Composer.retryJournal().catch((error) => journalError(describe(error))) }],
  });
}

const inRust = ({ chat, server, projectId }: Place) => (chat ? { server: chat.server, thread: chat.thread } : { server, project: projectId ?? undefined });
let files: Files = {
  count: (at) => Composer.draftFileCount(inRust(at)),
  recover: (at) => {
    stopWatching ??= Composer.onJournalError(journalError);
    return Composer.recover(inRust(at));
  },
  finishRecovery: (at, id, unchanged) => Composer.finishRecovery(inRust(at), id, unchanged),
  restored: (at, id) => Composer.restored(inRust(at), id),
  move: (from, to) => Composer.handOver(inRust(from), inRust(to)),
  drop: (at) => Composer.dropFiles(inRust(at)),
};
/** For invented data, which has no files in Rust. */
export const provideDraftFiles = (own: Files) => {
  files = own;
};

/** A second window and a reconnecting phone may open the same message at the same time. */
const reading = new Map<string, ReturnType<typeof recover>>();
const opened = new WeakMap<object, WeakRef<object>>();
const cells = (key: string) => ({ text: draftCell(key), contexts: contextCell(key) });
const inUse = new Map<string, ReturnType<typeof cells>>();

export function holdMessage(key: string) {
  if (inUse.has(key)) throw new Error("This draft is already being sent or moved. Try again when it finishes.");
  inUse.set(key, cells(key));
  return () => inUse.delete(key);
}

export async function savedMessage(at: Place, id: string) {
  if (!(await flushDrafts())) {
    toast({
      id: `restore-draft/${draftKey(at)}`,
      type: "error",
      title: "Could not save the restored draft",
      description: "Keep Vanish open until the draft is saved.",
      actions: [{ label: "Retry", onPress: () => void savedMessage(at, id) }],
    });
    return;
  }
  dismissToast(`restore-draft/${draftKey(at)}`);
  try {
    await files.restored?.(at, id);
  } catch (error) {
    journalError(describe(error));
  }
}

async function recover(at: Place, { text, contexts }: ReturnType<typeof cells>) {
  const key = draftKey(at);
  // Older versions saved only the text of a departing message.
  const legacy = `sending/${key}`;
  const [pending, , , left] = await Promise.all([files.recover?.(at), readDraft(key), readContexts(key), readDraft(legacy), readUnsent()]);
  batch(() => {
    if (left) restoreDraft(key, left);
    if (!pending) return;
    if (pending.arrived) {
      if (!pending.restored) return;
      const unchanged = !left && !wasEdited(text) && !wasEdited(contexts)
        && untracked(text) === pending.text && JSON.stringify(untracked(contexts)) === JSON.stringify(pending.contexts);
      if (files.finishRecovery?.(at, pending.id, unchanged)) {
        setDraft(key, "");
        clearContexts(key);
      }
    } else if (!pending.restored) {
      restoreDraft(key, pending.text);
      restoreContexts(key, pending.contexts as unknown as DraftContext[]);
    }
  });
  if (left && await flushDrafts()) setDraft(legacy, "");
  if (pending && !pending.arrived) {
    if (!pending.restored) await savedMessage(at, pending.id);
    if (pending.missingFiles) toast({ type: "error", title: "Some attachments are missing", description: "Check the restored draft and attach the files again before sending." });
    else if (!pending.restored) toast({ type: "warning", title: "Recovered a message without a receipt", description: "Check it before sending again. A retry uses the same message ID." });
  }
  return pending;
}

export async function readMessage(at: Place) {
  const key = draftKey(at);
  const current = reading.get(key);
  if (current) return current;
  const { text, contexts } = cells(key);
  if (opened.get(text)?.deref() === contexts) return;
  const loading = recover(at, { text, contexts }).then((pending) => {
    opened.set(text, new WeakRef(contexts));
    return pending;
  }).finally(() => reading.delete(key));
  reading.set(key, loading);
  return loading;
}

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

async function finishMove(key: string) {
  if (inUse.has(key) || !untracked(interruptedMoves).includes(key)) return;
  const release = holdMessage(key);
  try {
    const place = placeOf(key);
    await readMessage(place);
    settleDraft(key, await files.count?.(place) ?? 0);
    await flushDrafts();
  } catch (error) {
    toast({ type: "error", title: "Could not recover a moved draft", description: describe(error),
      actions: [{ label: "Retry", onPress: () => void finishMove(key) }] });
  } finally {
    release();
  }
}

/** All of a message goes to another place, under what is there already. With a new chat go the terminals and panels
 *  that are open beside it. */
export async function moveMessage(from: Place, to: Place, what: "message" | "chat", tools = false) {
  const [a, b] = [draftKey(from), draftKey(to)];
  if (a === b) return;
  const release = holdMessage(a);
  let releaseTo: (() => void) | undefined;
  let reserved = false;
  try {
    releaseTo = holdMessage(b);
    await Promise.all([readMessage(from), readMessage(to)]);
    reserved = reserveDraft(a, b, tools);
    const empty = reserved && untracked(() => !draft(b) && !draftContexts(b).length && !draftGroup(b));
    if (!(await flushDrafts())) throw new Error("Could not save the draft before moving it. Your files are still here.");
    const total = await files.move(from, to);
    const text = untracked(() => draft(a));
    const contexts = untracked(() => draftContexts(a));
    const group = untracked(() => draftGroup(a));
    let retire!: () => void;
    batch(() => {
      const retireText = copyDraft(a, b, total);
      const retireContexts = copyContexts(a, b);
      const offered = untracked(() => takeOfferedFiles(a));
      if (offered) offerFiles(b, offered.files, offered.send && from.server === to.server);
      if (group) setDraftGroup(b, group);
      retire = () => {
        retireText();
        retireContexts();
        if (untracked(() => draftGroup(a)) === group) setDraftGroup(a, null);
      };
    });
    if (from.server !== to.server && (contexts.some((item) => item.kind === "mention") || /\]\((?:\/|[a-z](:|%3a)|file:)/i.test(text))) {
      toast({ type: "warning", title: "Check local file links", description: "Attachments upload to the other computer. Links and file mentions still point to the original paths.", timeout: 0 });
    }
    if (!(await flushDrafts())) throw new Error("The new draft could not be saved. The original text is still here.");
    if (text !== untracked(() => draft(a)) || contexts !== untracked(() => draftContexts(a))) {
      throw new Error("The original draft changed during the move. Both copies were kept.");
    }
    let publish: (() => void) | undefined;
    if (what === "chat" && from.server === to.server) {
      try {
        publish = await moveNewChatId(from.server, from.projectId, to.projectId);
      } catch (error) {
        // The ids still belong to the original owners. Undo only our copy into an empty slot.
        const ours = () => empty && untracked(() => {
          const there = draftContexts(b);
          return draft(a) === text && draftContexts(a) === contexts && draftGroup(a) === group
            && draft(b) === text && draftGroup(b) === group
            && there.length === contexts.length && contexts.every((item, index) => there[index] === item);
        });
        if (ours() && (await files.count?.(to) ?? total) === total) {
          const restored = await files.move(to, from);
          batch(() => {
            draftCarries(a, "files", restored);
            draftCarries(b, "files", 0);
            if (!ours()) return;
            const offered = untracked(() => takeOfferedFiles(b));
            if (offered) offerFiles(a, offered.files, offered.send);
            clearContexts(b);
            setDraftGroup(b, null);
            setDraft(b, "");
            releaseDraftTools(b);
          });
          await flushDrafts();
        }
        throw error;
      }
    }
    batch(() => {
      publish?.();
      retire();
    });
    await flushDrafts();
  } finally {
    releaseTo?.();
    release();
    if (reserved) await finishMove(b);
  }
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
  await readMessage(newIn(at));
  const tools = await hasNewChatTools(at, hasDraftPanels);
  if (!isUnsent(draftKey(newIn(at))) && !tools) return;
  const beside = besideOf(at);
  const choice = untracked(() => workspaceChoice(at.server, at.projectId));
  await moveMessage(newIn(at), beside, "chat", tools);
  workspaces.set(draftKey(beside), choice);
  clearWorkspaceChoice(at.server, at.projectId);
}

// One after the other: a second press must not take apart what the first one is putting together.
let last: Promise<void> = Promise.resolve();
const inTurn = (work: () => Promise<void>) => (last = last.then(work).catch((error) => {
  toast({ type: "error", title: "Could not open the new chat", description: error instanceof Error ? error.message : String(error) });
}));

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

/** Automatic placement only navigates between empty drafts. Never set aside, upload or
 *  transfer writing that arrived while an earlier capacity request was in flight. */
export const startEmptyOn = (from: NewChat, to: NewChat, stillWanted: () => boolean, starting: () => void) =>
  inTurn(async () => {
    const places = [newIn(from), newIn(to)];
    await Promise.all([choicesLoaded, ...places.map(readMessage)]);
    const empty = (place: Place) => {
      const key = draftKey(place);
      return !isUnsent(key) && !draft(key) && !draftContexts(key).length && !draftGroup(key)
        && !hasWorkspaceChoice(place.server, place.projectId);
    };
    if (!untracked(() => stillWanted() && places.every(empty))) return;
    starting();
    replace({ name: "draft", server: to.server, projectId: to.projectId });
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
      await moveMessage(placeOf(key), newIn(project), "chat");
      workspaces.delete(key);
      if (workspace) setWorkspaceChoice(project.server, project.projectId, workspace);
    }
    show(project);
  });

/** Those of this run: they can still come back. */
const discardedNow = new Set<string>();
let discardOptions: (key: string) => (() => void) | undefined = () => undefined;
/** Move the composer's unsaved choices out of the way until Undo. */
export const provideDraftDiscard = (discard: typeof discardOptions) => { discardOptions = discard; };

async function forget(key: string) {
  discardedNow.add(key);
  await readMessage(placeOf(key));
  await retireNewChatId(placeOf(key));
  files.drop(placeOf(key));
  draftCarries(key, "files", 0);
  clearContexts(key);
  setDraftGroup(key, null);
  setDraft(key, "");
  releaseDraftTools(key);
  discardedNow.delete(key);
}

/** Takes a message out of sight. It can come back until it is forgotten. */
export async function discardMessage(key: string) {
  const from = placeOf(key);
  const away: Place = { chat: null, server: from.server, projectId: `#discarded-${contextId()}` };
  const awayKey = draftKey(away);
  discardedNow.add(awayKey);
  const parked = !from.chat && from.projectId?.includes("#");
  const tools = untracked(unsentChats).some((item) => item.key === key && item.tools);
  await moveMessage(from, away, parked ? "chat" : "message", tools);
  const restore = discardOptions(key);
  return {
    async back() {
      const [text, contexts] = await Promise.all([readDraft(key), readContexts(key)]);
      if (text.trim() || contexts.length > 0) throw new Error("The draft has new content.");
      await moveMessage(away, from, parked ? "chat" : "message", tools);
      restore?.();
      discardedNow.delete(awayKey);
    },
    forget: () => {
      if (parked && !isUnsent(key)) workspaces.delete(key);
      void forget(awayKey).catch((error) => console.warn("A discarded draft could not be removed", error));
    },
  };
}

/** Forgets what was discarded shortly before the app ended, while the caller lives. */
export function useDiscarded() {
  effect(() => {
    for (const key of interruptedMoves()) void untracked(() => finishMove(key));
    for (const key of discardedDrafts()) if (!discardedNow.has(key)) void untracked(() => forget(key)).catch((error) => console.warn("A discarded draft could not be removed", error));
  });
}
