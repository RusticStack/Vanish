// The chats in whose terminals a program runs, such as a dev server.
import { cleanup, computed, effect, signal, untracked } from "nsh";
import { BusyTerminalFeed, Live, type BusyTerminals } from "vanish-native";
import { chatKey, client, type ChatRef } from "../../shell/api";
import { instanceState } from "../../shell/instance";

const sample = (server: string): BusyTerminals[] => (server === "local" ? ["queue", "run"].map((thread) => ({ thread, terminals: ["term-1"] })) : []);

const all = signal<ReadonlyMap<string, readonly string[]>>(new Map());

/** The terminals of a chat that run something. */
export const runningTerminals = (chat: ChatRef) => all().get(chatKey(chat));
export const terminalWords = (count: number) => (count === 1 ? "1 terminal process running" : `${count} terminal processes running`);

/** Follows every server while its caller lives. */
export function useRunningTerminals() {
  const servers = computed(() => client().connections().map((connection) => connection.server).join("\n"));
  effect(() => {
    const parts = new Map<string, readonly BusyTerminals[]>();
    const take = (server: string, chats: readonly BusyTerminals[]) => {
      parts.set(server, chats);
      all.set(new Map([...parts].flatMap(([server, chats]) => chats.map((chat) => [chatKey({ server, thread: chat.thread }), chat.terminals] as const))));
    };
    for (const server of servers().split("\n").filter(Boolean)) {
      if (Live.fixtures()) {
        untracked(() => take(server, sample(server)));
        continue;
      }
      const feed = new BusyTerminalFeed(server);
      const read = (): void => untracked(() => take(server, state()));
      const { state, end } = instanceState(feed, () => feed.now(), read);
      read();
      cleanup(end);
    }
  });
}
