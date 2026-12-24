// The chat of the window in front. A popped-out chat has a window of its own, so what the user
// does there is about that chat and not about the one in the main window.
import { cleanup, computed, signal } from "nsh";
import { focusedWindow } from "nsh/desktop";
import { sameChat, type ChatRef } from "./client";
import { currentChat } from "./navigation";

const popouts = signal<ReadonlyMap<string, ChatRef>>(new Map());

/** The chats that have a window of their own. */
export const poppedOut = (): readonly ChatRef[] => [...popouts().values()];

/** Says which chat a window shows, while the caller lives. */
export function showsChat(window: string, chat: ChatRef) {
  const change = (to: (all: Map<string, ChatRef>) => void) =>
    popouts.update((before) => {
      const all = new Map(before);
      to(all);
      return all;
    });
  change((all) => all.set(window, chat));
  cleanup(() => change((all) => all.delete(window)));
}

/** Whether a chat is in a window of its own. Reactive. */
export const hasWindow = (chat: ChatRef) => [...popouts().values()].some((shown) => sameChat(shown, chat));

/** The popped-out chat in front, if one is. Reactive. */
export const popoutInFront = computed(() => popouts().get(focusedWindow()?.id ?? "") ?? null);

/** Reactive. */
export const chatInFront = computed(() => popoutInFront() ?? currentChat());
