// System notifications and the count on the app's icon.
import { computed, effect, Notifications } from "nsh";
import { focusedWindow, windows } from "nsh/desktop";
import { client, type ChatRef } from "./client";
import { navigate } from "./navigation";
import { parseLink } from "./links";

/** Threads that wait for the user or have something unread. */
export const attentionCount = () => client().threads().filter((thread) => thread.attention !== null || thread.unread).length;

export function focusMain() {
  windows().find((window) => window.main)?.focus();
}

/** Tells the user about a chat while the app is not in front. */
export async function notify(chat: ChatRef, title: string, body: string) {
  if (focusedWindow()) return;
  try {
    if ((await Notifications.requestPermission()) !== "granted") return;
    await Notifications.show({ id: `vanish://thread/${chat.server}/${chat.thread}`, title, body });
  } catch (error) {
    console.warn("notification not shown", error);
  }
}

export function useNotifications() {
  // Only a change of the number reaches the system.
  const badge = computed(attentionCount);
  const stop = Notifications.on("press", (event) => {
    const to = parseLink(event.id);
    if (to) navigate(to);
    focusMain();
  });
  effect(() => {
    const count = badge();
    void Notifications.setBadge(count).catch((error) => console.warn("badge not set", error));
  });
  return stop;
}
