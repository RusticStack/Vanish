// The search over all chats finds one by its messages: that chat opens with find on the same words.
import { signal } from "nsh";
import type { ChatRef } from "./client";

export interface FindWish {
  chat: ChatRef;
  query: string;
  /** The message to start at. */
  message?: string | null;
}

/** Set until the chat takes it. */
export const askedToFind = signal<FindWish | null>(null);

/** A message quotes an answer of another chat: that chat opens at it. Set until the chat takes it. */
export const askedToShow = signal<{ chat: ChatRef; message: string; quote: string } | null>(null);
