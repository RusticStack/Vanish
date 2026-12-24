// The folder a chat works in.
import { cleanup, computed, effect, untracked, type Accessor } from "nsh";
import { ChatFolder, type ChatFolderState } from "vanish-native";
import type { ChatRef } from "./client";
import { instanceState } from "./instance";

export type { ChatFolderState };

/** Where a chat works: its folder, branch and turns. Follows the chat. */
export function chatFolder(chat: Accessor<ChatRef | null>, project: Accessor<string | null>, server: Accessor<string>): Accessor<ChatFolderState> {
  const target = computed(() => JSON.stringify([server(), chat()?.thread ?? null, project()]));
  const folder = computed(() => {
    const [on, thread, of] = JSON.parse(target()) as [string, string | null, string | null];
    return untracked(() => {
      const rust = new ChatFolder(on, thread, of);
      return instanceState(rust, () => rust.now());
    });
  });
  effect(() => {
    const { end } = folder();
    cleanup(end);
  });
  return () => folder().state();
}
