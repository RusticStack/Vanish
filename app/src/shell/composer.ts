// What other areas do to the message a user is writing.
import { untracked } from "nsh";
import { Composer } from "vanish-native";
import { chatKey, type ChatRef } from "./client";
import { draft, setDraft } from "./drafts";

export interface DraggedChat {
  chat: ChatRef;
  title: string;
}

let read: (dragged: unknown) => readonly DraggedChat[] = () => [];
/** The sidebar says which chats a drag carries: one, those of a group, or the selected ones. */
export const provideDraggedChats = (reader: typeof read) => {
  read = reader;
};
/** Empty when something else is dragged. */
export const draggedChats = (dragged: unknown) => read(dragged);

/** What a drag from the file tree carries: a path from the chat's folder. Null when something else is dragged. */
export const draggedFile = (dragged: unknown) =>
  typeof dragged === "object" && dragged !== null && "mention" in dragged ? String(dragged.mention) : null;

/** How a message names a chat, so that its agent can read it. */
export const chatLink = (chat: ChatRef, title: string) => Composer.chatLink(chat.thread, title);

/** Puts `chat` at the end of what the user is writing to `parent`, once. Its agent can then read it. */
export function addChatToMessage(parent: ChatRef, chat: ChatRef, title: string) {
  const key = chatKey(parent);
  const text = untracked(() => draft(key));
  const link = chatLink(chat, title);
  if (text.includes(link.slice(link.lastIndexOf("](")))) return;
  setDraft(key, `${text}${text && !/\s$/.test(text) ? " " : ""}${link} `);
}
