// What chats tell the user: a toast in the app, a notification of the system or a sound, as the
// settings say; and the count on the app's icon.
import { computed, effect, lifecycle, Notifications, cleanup, Sound, untracked } from "nsh";
import { focusedWindow, Window, windows } from "nsh/desktop";
import type { Alert } from "vanish-native";
import asksSound from "../../assets/sounds/asks.mp3";
import finishedSound from "../../assets/sounds/finished.mp3";
import { scoped } from "../features/sidebar/state";
import { dismissToast, onPhone, toast, type ToastType } from "../ui";
import { chatKey, client, findThread, sameChat, type ChatRef } from "./client";
import { parseLink } from "./links";
import { currentChat, navigate, openFresh } from "./navigation";
import { setting } from "./settings";

const attentionCount = () => client().waiting();

/** The id of the window a chat is popped out to. */
export const chatWindowId = (chat: ChatRef) => `chat-${chatKey(chat)}`;

export function focusMain() {
  windows().find((window) => window.main)?.focus();
}

/** Goes to the chat where it is: in its own window, or in the main one. */
function openChat(chat: ChatRef) {
  if (onPhone()) return openFresh({ name: "chat", chat });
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
/** `elsewhere` is no place in the app: a press on the notification only brings the app to the front. */
const noticeId = (chat: ChatRef, elsewhere: boolean) => `vanish://${elsewhere ? "elsewhere" : "thread"}/${chat.server}/${chat.thread}`;

/** Whether notifications of this computer may show. They outlive the app, so at its start some may. */
let someShow = true;

function closeNotice(id: string) {
  if (onPhone() || !someShow) return;
  void Notifications.close(id).catch((error) => console.warn("notification not closed", error));
}

/** The user came back. */
function closeNotices() {
  if (onPhone() || !someShow) return;
  someShow = false;
  void Notifications.closeAll().catch((error) => console.warn("notifications not closed", error));
}

async function notice(id: string, title: string, body: string) {
  try {
    if ((await Notifications.permission()) !== "granted") return;
    someShow = true;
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

/** The app has the user's eyes. A phone has no windows. */
export const inFront = () => (onPhone() ? lifecycle() === "active" : focusedWindow() !== null);

const isWatched = (chat: ChatRef) => {
  if (onPhone()) return inFront() && sameChat(currentChat(), chat);
  const window = focusedWindow();
  if (!window) return false;
  return window.main ? sameChat(currentChat(), chat) && !Window.get(chatWindowId(chat)) : window.id === chatWindowId(chat);
};

/** Its project shows in the sidebar: a choice of some projects quiets the others. */
function isShown(chat: ChatRef) {
  const projects = untracked(scoped);
  const project = untracked(() => findThread(chat))?.projectId;
  return projects.length === 0 || projects.some((one) => one.members.some((member) => member.server === chat.server && member.id === project));
}

function tell(alert: Alert) {
  const chat = { server: alert.server, thread: alert.thread };
  const id = noticeId(chat, alert.origin != null);
  const description = alert.origin ? `${alert.title} · ${alert.origin}` : alert.title;
  if (alert.kind === "cleared") {
    dismissToast(toastId(chat));
    return closeNotice(id);
  }
  if (!isShown(chat)) return;
  const { title, tone } = words[alert.kind];
  // On a phone the service in Rust notifies, with the sound of its channel.
  const quiet = onPhone() || (alert.kind === "finished" && setting("notificationsOnlyWhenNeeded"));
  const mode = quiet ? "off" : setting("notificationMode");
  if (mode === "sound" || mode === "notifications-and-sound") void play(alert.kind === "finished" ? finishedSound : asksSound);
  if (isWatched(chat)) return;
  if (inFront()) {
    if (!setting("inAppNotificationsEnabled")) return;
    const actions = alert.origin ? [] : [{ label: "Open thread", onPress: () => openChat(chat) }];
    toast({ id: toastId(chat), type: tone, title, description, timeout: 5000, actions });
  } else if (mode === "notifications" || mode === "notifications-and-sound") {
    void notice(id, title, description);
  }
}

export function useNotifications() {
  // Only a change of the number reaches the system.
  const badge = computed(() => (["notifications", "notifications-and-sound"].includes(setting("notificationMode")) ? attentionCount() : 0));
  cleanup(
    Notifications.on("press", (event) => {
      const to = parseLink(event.id);
      if (to?.name === "chat") return openChat(to.chat);
      focusMain();
    }),
  );
  // Android has no count of its own on an icon.
  effect(() => {
    if (onPhone()) return;
    const count = badge();
    void Notifications.setBadge(count).catch((error) => console.warn("badge not set", error));
  });
  effect(() => {
    if (focusedWindow()) closeNotices();
  });
  effect(() => {
    const chat = currentChat();
    if (chat) dismissToast(toastId(chat));
  });
  // A phone's service notifies also while the app is visible behind the list of recent apps, and hears it here.
  const wanted = computed(() => onPhone() || setting("notificationMode") !== "off" || setting("inAppNotificationsEnabled"));
  effect(() => {
    if (wanted()) cleanup(client().onAlerts((alerts) => alerts.forEach(tell)));
  });
}
