// What other areas do to the message a user is writing.
import { untracked } from "nsh";
import { Composer } from "vanish-native";
import { chatKey, type ChatRef } from "./client";
import { draft, setDraft } from "./drafts";

/** Puts `chat` at the end of what the user is writing to `parent`, once. Its agent can then read it. */
export function addChatToMessage(parent: ChatRef, chat: ChatRef, title: string) {
  const key = chatKey(parent);
  const text = untracked(() => draft(key));
  const link = Composer.chatLink(chat.thread, title);
  if (text.includes(link.slice(link.lastIndexOf("](")))) return;
  setDraft(key, `${text}${text && !/\s$/.test(text) ? " " : ""}${link} `);
}
