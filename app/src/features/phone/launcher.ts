// The menu of the app's icon: a new chat, and the chats opened last on this phone.
import { effect, signal, Storage } from "nsh";
import { OtherApps } from "vanish-native";
import { chatKey, currentChat, findThread } from "../../shell/api";
import { computers } from "./computers";

const KEY = "vanish.launcher";
const CHATS = 3;

interface Opened {
  server: string;
  thread: string;
  title: string;
}

/** Null until the chats of the last run are read. */
const opened = signal<readonly Opened[] | null>(null);

export function useLauncher() {
  void Storage.getItem(KEY)
    .then((text) => opened.set(text ? (JSON.parse(text) as Opened[]) : []))
    .catch((error) => {
      console.warn("the chats of the launcher could not be read", error);
      opened.set([]);
    });
  effect(() => {
    const chat = currentChat();
    const title = chat && findThread(chat)?.title;
    const before = opened();
    if (!chat || !title || !before) return;
    const [last] = before;
    if (last && chatKey(last) === chatKey(chat) && last.title === title) return;
    const next = [{ ...chat, title }, ...before.filter((other) => chatKey(other) !== chatKey(chat))].slice(0, CHATS);
    opened.set(next);
    void Storage.setItem(KEY, JSON.stringify(next)).catch((error) => console.warn("the chats of the launcher could not be saved", error));
  });
  effect(() => {
    const chats = opened();
    const known = new Set(computers().computers.map((computer) => computer.id));
    if (!chats) return;
    const links = chats.filter((chat) => known.has(chat.server)).map((chat) => ({ title: chat.title, link: `vanish://thread/${chatKey(chat)}` }));
    OtherApps.offer([{ title: "New chat", link: "vanish://new" }, ...links]);
  });
}
