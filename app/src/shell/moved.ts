// A chat that goes on on another computer: asking where to, and following it there.
import { effect, signal, untracked } from "nsh";
import { toast } from "../ui";
import { chatKey, client, findThread, sameChat, type ChatRef } from "./client";
import { currentChat, navigate, replace } from "./navigation";
import { moveMessage } from "./unsent";
import { takeMoveNotes } from "./move-notes";

export interface MoveChoice {
  chat: ChatRef;
  schedule?: { run: string; stopFirst: boolean };
}

/** The menu captures the turn. Opening the picker cannot retarget a later one. */
export const movingAway = signal<MoveChoice | null>(null);
export const askPlace = (chat: ChatRef, schedule?: MoveChoice["schedule"]) => movingAway.set({ chat, schedule });

const place = (chat: ChatRef) => ({ chat, server: chat.server, projectId: null });
const moving = new Map<string, Promise<void>>();

function follow(chat: ChatRef): ChatRef | null {
  const key = findThread(chat)?.movedTo;
  const there = key ? client().threads.find(key) : undefined;
  return there ? { server: there.server, thread: there.id } : null;
}

/** What was typed here and not sent goes along. */
function takeAlong(from: ChatRef, to: ChatRef) {
  const key = chatKey(from);
  const active = moving.get(key);
  if (active) return active;
  const transfer = Promise.all([moveMessage(place(from), place(to), "message"), takeMoveNotes(from, to)])
    .then(() => {}).finally(() => moving.delete(key));
  moving.set(key, transfer);
  return transfer;
}

export async function openMoved(chat: ChatRef) {
  const there = untracked(() => follow(chat));
  if (!there) throw new Error("The other computer is not connected here.");
  const previous = untracked(currentChat);
  await takeAlong(chat, there);
  if (untracked(currentChat) !== previous && !sameChat(untracked(currentChat), previous)) return;
  navigate({ name: "chat", chat: there });
}

/** The chat on screen is looked at where it goes on. */
export function useMovedChat() {
  effect(() => {
    const chat = currentChat();
    const there = chat && follow(chat);
    if (!there || chatKey(there) === chatKey(chat)) return;
    untracked(() => {
      if (moving.has(chatKey(chat))) return;
      void takeAlong(chat, there).then(() => {
        if (sameChat(currentChat(), chat) && sameChat(follow(chat), there)) replace({ name: "chat", chat: there });
      }).catch((error) => {
        toast({ type: "error", title: "Could not move the draft", description: error instanceof Error ? error.message : String(error) });
      });
    });
  });
}
