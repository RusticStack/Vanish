// The `Client` over vanish-client, which runs in Rust.
import { computed } from "nsh";
import { Alerts, Connections, Keybindings, Live, LocalServer, Projects, Threads } from "vanish-native";
import type { Client } from "./client";
import { APP_KEYBINDINGS } from "./keys/defaults";
import { liveList, liveValue } from "./live";

const notYet = () => Promise.reject(new Error("Not available yet."));

export function nativeClient(): Client {
  void Live.run();
  void LocalServer.keep();
  const shortcuts = liveValue({ now: Keybindings.inUse, onChange: Keybindings.onInUse });
  return {
    connections: liveValue(Connections),
    projects: liveValue(Projects),
    threads: liveList(Threads),
    waiting: liveValue({ now: Threads.waiting, onChange: Threads.onWaiting }),
    // The chat reads its rows from its own module.
    rows: () => [],
    keybindings: computed(() => {
      const rules = shortcuts();
      // Here Ctrl and "mod" are the same key.
      return rules && [...APP_KEYBINDINGS, ...rules.map((rule) => ({ ...rule, keys: rule.keys.replace(/\bctrl\b/, "mod"), when: rule.when ?? undefined }))];
    }),
    localServer: liveValue(LocalServer),
    working: liveValue({ now: Threads.working, onChange: Threads.onWorking }),
    onAlerts: (listener) => Alerts.listen(listener),
    renameThread: ({ server, thread }, title) => Threads.rename(server, thread, title),
    setThreadPinned: ({ server, thread }, pinned) => Threads.setPinned(server, thread, pinned),
    setThreadSettled: ({ server, thread }, settled) => Threads.setSettled(server, thread, settled),
    markRead: ({ server, thread }) => Threads.markRead(server, thread),
    deleteThread: ({ server, thread }) => Threads.delete(server, thread),
    sendMessage: ({ server, thread }, text) => Threads.send(server, thread, text),
    startFromPullRequest: notYet,
    cloneRepository: notYet,
    retryLocalServer: () => LocalServer.retry(),
    stopLocalServer: () => LocalServer.stop(),
  };
}
