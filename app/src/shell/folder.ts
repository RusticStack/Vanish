// The folder a chat works in.
import { cleanup, computed, effect, signal, type Accessor } from "nsh";
import { ChatFolder, type ChatFolderState } from "vanish-native";
import type { ChatRef } from "./client";

export type { ChatFolderState };

/** Where a chat works: its folder, branch and turns. Follows the chat. */
export function chatFolder(chat: Accessor<ChatRef | null>, project: Accessor<string | null>, server: Accessor<string>): Accessor<ChatFolderState | null> {
  const state = signal<ChatFolderState | null>(null);
  const target = computed(() => JSON.stringify([server(), chat()?.thread ?? null, project()]));
  effect(() => {
    const [on, thread, of] = JSON.parse(target()) as [string, string | null, string | null];
    const folder = new ChatFolder(on, thread, of);
    state.set(folder.now());
    folder.onChange(() => state.set(folder.now()));
    cleanup(() => folder.dispose());
  });
  return state;
}
