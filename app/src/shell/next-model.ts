// The account and model the next message of a chat goes out with. Its composer says so, and the chat
// shows what follows from it.
import { signal, untracked } from "nsh";
import { chatKey, type ChatRef } from "./client";

export interface NextModel {
  instance: string;
  model: string;
}

const next = signal<Readonly<Record<string, NextModel>>>({});

export const nextModel = (chat: ChatRef): NextModel | null => next()[chatKey(chat)] ?? null;

/** `null` when nothing is chosen, or when the message starts a session of its own. */
export function setNextModel(chat: ChatRef, model: NextModel | null) {
  const { [chatKey(chat)]: before, ...others } = untracked(next);
  if (before?.instance === model?.instance && before?.model === model?.model) return;
  next.set(model ? { ...others, [chatKey(chat)]: model } : others);
}
