// What chats tell the user: a toast in the app, a notification of the system or a sound, as the
// settings say; and the count on the app's icon.
import { computed, effect, Notifications, cleanup, Sound } from "nsh";
import { focusedWindow, Window, windows } from "nsh/desktop";
import type { Alert } from "vanish-native";
import asksSound from "../../assets/sounds/asks.mp3";
import finishedSound from "../../assets/sounds/finished.mp3";
import { dismissToast, toast, type ToastType } from "../ui";
import { chatKey, client, sameChat, type ChatRef } from "./client";
import { parseLink } from "./links";
import { currentChat, navigate } from "./navigation";
import { setting } from "./settings";

/** Threads that wait for the user or have something unread. */
export const attentionCount = () => client().waiting();

/** The id of the window a chat is popped out to. */
export const chatWindowId = (chat: ChatRef) => `chat-${chatKey(chat)}`;

export function focusMain() {
  windows().find((window) => window.main)?.focus();
}

/** Goes to the chat where it is: in its own window, or in the main one. */
function openChat(chat: ChatRef) {
  const own = Window.get(chatWindowId(chat));
  if (own) return own.focus();
  navigate({ name: "chat", chat });
  focusMain();
}

const words: Record<Exclude<Alert["kind"], "cleared">, { title: string; tone: ToastType }> = {
  finished: { title: "Thread completed", tone: "success" },
  failed: { title: "Thread failed", tone: "error" },
  limited: { title: "Usage limit reached", tone: "warning" },
  approval: { title: "Approval needed", tone: "warning" },
  question: { title: "Input needed", tone: "warning" },
};

const toastId = (chat: ChatRef) => `alert-${chatKey(chat)}`;
const noticeId = (chat: ChatRef) => `vanish://thread/${chat.server}/${chat.thread}`;

/** The notifications that show, taken down when the user comes back. */
const shown = new Set<string>();

function closeNotice(id: string) {
  if (!shown.delete(id)) return;
  void Notifications.close(id).catch((error) => console.warn("notification not closed", error));
}

async function notice(chat: ChatRef, title: string, body: string) {
  const id = noticeId(chat);
  try {
    if ((await Notifications.permission()) !== "granted") return;
    shown.add(id);
    // The app plays its own sound, when it is wanted.
    await Notifications.show({ id, title, body, silent: true });
  } catch (error) {
    console.warn("notification not shown", error);
  }
}

async function play(source: string) {
  try {
    // Loading what is loaded already shares it.
    (await Sound.load(source)).play();
  } catch (error) {
    console.warn("sound not played", error);
  }
}

const isWatched = (chat: ChatRef) => {
  const window = focusedWindow();
  if (!window) return false;
  return window.main ? sameChat(currentChat(), chat) && !Window.get(chatWindowId(chat)) : window.id === chatWindowId(chat);
};

function tell(alert: Alert) {
  const chat = { server: alert.server, thread: alert.thread };
  if (alert.kind === "cleared") {
    dismissToast(toastId(chat));
    return closeNotice(noticeId(chat));
  }
  const { title, tone } = words[alert.kind];
  const mode = alert.kind === "finished" && setting("notificationsOnlyWhenNeeded") ? "off" : setting("notificationMode");
  if (mode === "sound" || mode === "notifications-and-sound") void play(alert.kind === "finished" ? finishedSound : asksSound);
  if (isWatched(chat)) return;
  if (focusedWindow()) {
    if (!setting("inAppNotificationsEnabled")) return;
    toast({ id: toastId(chat), type: tone, title, description: alert.title, timeout: 5000, actions: [{ label: "Open thread", onPress: () => openChat(chat) }] });
  } else if (mode === "notifications" || mode === "notifications-and-sound") {
    void notice(chat, title, alert.title);
  }
}

export function useNotifications() {
  // Only a change of the number reaches the system.
  const badge = computed(attentionCount);
  cleanup(
    Notifications.on("press", (event) => {
      const to = parseLink(event.id);
      if (to?.name === "chat") return openChat(to.chat);
      focusMain();
    }),
  );
  effect(() => {
    const count = badge();
    void Notifications.setBadge(count).catch((error) => console.warn("badge not set", error));
  });
  effect(() => {
    if (focusedWindow()) for (const id of [...shown]) closeNotice(id);
  });
  effect(() => {
    const chat = currentChat();
    if (chat) dismissToast(toastId(chat));
  });
  const wanted = computed(() => setting("notificationMode") !== "off" || setting("inAppNotificationsEnabled"));
  effect(() => {
    if (wanted()) cleanup(client().onAlerts((alerts) => alerts.forEach(tell)));
  });
}
