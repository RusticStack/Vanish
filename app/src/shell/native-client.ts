// The `Client` over vanish-client, which runs in Rust.
import { Connections, Live, Projects, Threads } from "vanish-native";
import type { Client } from "./client";
import { liveList, liveValue } from "./live";

const notYet = () => Promise.reject(new Error("Not available yet."));

export function nativeClient(): Client {
  void Live.run();
  return {
    connections: liveValue(Connections),
    projects: liveValue(Projects),
    threads: liveList(Threads),
    waiting: liveValue({ now: Threads.waiting, onChange: Threads.onWaiting }),
    // The chat reads its rows from its own module.
    rows: () => [],
    keybindings: () => null,
    renameThread: ({ server, thread }, title) => Threads.rename(server, thread, title),
    setThreadPinned: ({ server, thread }, pinned) => Threads.setPinned(server, thread, pinned),
    setThreadSettled: ({ server, thread }, settled) => Threads.setSettled(server, thread, settled),
    markRead: ({ server, thread }) => Threads.markRead(server, thread),
    deleteThread: ({ server, thread }) => Threads.delete(server, thread),
    sendMessage: ({ server, thread }, text) => Threads.send(server, thread, text),
    startFromPullRequest: notYet,
    cloneRepository: notYet,
  };
}
