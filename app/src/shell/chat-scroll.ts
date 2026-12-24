// The message field scrolls its chat with the page keys. A chat says how, the field asks.
import { cleanup } from "nsh";
import { chatKey, type ChatRef } from "./client";

export type ChatScroll = "pageUp" | "pageDown" | "start" | "end";

const chats = new Map<string, (to: ChatScroll) => void>();

/** Until the providing component goes away. */
export function provideChatScroll(chat: ChatRef, scroll: (to: ChatScroll) => void) {
  const key = chatKey(chat);
  chats.set(key, scroll);
  cleanup(() => {
    if (chats.get(key) === scroll) chats.delete(key);
  });
}

/** False when the chat is not on screen. */
export function scrollChat(chat: ChatRef | null, to: ChatScroll): boolean {
  const scroll = chat && chats.get(chatKey(chat));
  scroll?.(to);
  return !!scroll;
}
