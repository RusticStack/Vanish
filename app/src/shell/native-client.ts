// The `Client` over vanish-client, which runs in Rust.
import { computed } from "nsh";
import { Alerts, Connections, Keybindings, LocalServer, Machines, Projects, Threads } from "vanish-native";
import type { Client } from "./client";
import { APP_KEYBINDINGS } from "./keys/defaults";
import { liveList, liveValue } from "./live";

export function nativeClient(): Client {
  const localKey = LocalServer.key();
  void LocalServer.keep();
  const shortcuts = liveValue({ now: Keybindings.inUse, onChange: Keybindings.onInUse });
  return {
    localKey,
    connections: liveValue(Connections),
    projects: liveValue(Projects),
    threads: liveList(Threads),
    waiting: liveValue({ now: Threads.waiting, onChange: Threads.onWaiting }),
    keybindings: computed(() => {
      const rules = shortcuts();
      // Here Ctrl and "mod" are the same key.
      return rules && [...APP_KEYBINDINGS, ...rules.map((rule) => ({ ...rule, keys: rule.keys.replace(/\bctrl\b/, "mod"), when: rule.when ?? undefined }))];
    }),
    localServer: liveValue(LocalServer),
    working: liveValue({ now: Threads.working, onChange: Threads.onWorking }),
    onAlerts: (listener) => Alerts.listen(listener),
    renameThread: ({ server, thread }, title) => Threads.rename(server, thread, title),
    markRead: ({ server, thread }) => Threads.markRead(server, thread),
    deleteThread: ({ server, thread }) => Threads.delete(server, thread),
    retryLocalServer: () => LocalServer.retry(),
    updateServer: (server) => Connections.update(server),
    endServer: (server) => (server === localKey ? LocalServer.stop() : Machines.end(server)),
    quitEffects: () => LocalServer.quitEffects(),
  };
}
