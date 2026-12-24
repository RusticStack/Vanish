// A chat that goes on on another computer: asking where to, and following it there.
import { effect, signal, untracked } from "nsh";
import { chatKey, client, findThread, type ChatRef } from "./client";
import { draftKey, moveContexts } from "./contexts";
import { moveDraft } from "./drafts";
import { currentChat, navigate, replace } from "./navigation";

/** The chat whose next computer is being chosen. */
export const movingAway = signal<ChatRef | null>(null);
export const askPlace = (chat: ChatRef) => movingAway.set(chat);

const keyOf = (chat: ChatRef) => draftKey({ chat, server: chat.server, projectId: null });

function follow(chat: ChatRef): ChatRef | null {
  const key = findThread(chat)?.movedTo;
  const there = key ? client().threads.find(key) : undefined;
  return there ? { server: there.server, thread: there.id } : null;
}

/** What was typed here and not sent goes along. */
function takeAlong(from: ChatRef, to: ChatRef) {
  moveContexts(keyOf(from), keyOf(to));
  moveDraft(keyOf(from), keyOf(to));
}

export async function openMoved(chat: ChatRef) {
  const there = untracked(() => follow(chat));
  if (!there) throw new Error("The other computer is not connected here.");
  takeAlong(chat, there);
  navigate({ name: "chat", chat: there });
}

/** The chat on screen is looked at where it goes on. */
export function useMovedChat() {
  effect(() => {
    const chat = currentChat();
    const there = chat && follow(chat);
    if (!there || chatKey(there) === chatKey(chat)) return;
    untracked(() => {
      takeAlong(chat, there);
      replace({ name: "chat", chat: there });
    });
  });
}
