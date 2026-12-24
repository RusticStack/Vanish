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
