// The commands of the open thread and of moving between threads, for the shortcuts, the palette
// and the title's menu.
import { untracked } from "nsh";
import { chatInFront, chatKey, type ChatRef, client, currentChat, findThread, modHeld, registerCommands, setSetting, setting } from "../../shell/api";
import { act, lastUndo, newThread, openThread, undo } from "./actions";
import { sidebarData, type Action, type Row } from "./data";
import { askSnooze } from "./snooze-dialog";

/** Rows show their number while Ctrl rests. */
export const jumpHints = () => setting("sidebarOpen") && modHeld();

const chatOf = (row: Row): ChatRef | null => (row.thread ? { server: row.thread.server, thread: row.thread.thread } : null);

function rows(): { key: string; row: Row }[] {
  const data = sidebarData();
  return untracked(() => data.keys().map((key) => ({ key, row: data.row(key) })));
}

function jump(number: number) {
  const chat = rows().map(({ row }) => (row.jump === number ? chatOf(row) : null)).find(Boolean);
  if (chat) openThread(chat);
}

function step(by: 1 | -1) {
  const chats = rows().flatMap(({ row }) => chatOf(row) ?? []);
  if (chats.length === 0) return;
  const open = untracked(currentChat);
  const at = open ? chats.findIndex((chat) => chatKey(chat) === chatKey(open)) : -1;
  openThread(chats[at < 0 ? (by === 1 ? 0 : chats.length - 1) : (at + by + chats.length) % chats.length]!);
}

export function useThreadCommands() {
  const thread = () => {
    const chat = chatInFront();
    return chat ? findThread(chat) : undefined;
  };
  const inThread = () => thread() !== undefined;
  const does = (action: Action) => () => void act([untracked(chatInFront)!], action);
  registerCommands([
    ...Array.from({ length: 9 }, (_, index) => ({ id: `thread.jump.${index + 1}`, run: () => jump(index + 1) })),
    { id: "thread.next", title: "Next thread", run: () => step(1) },
    { id: "thread.previous", title: "Previous thread", run: () => step(-1) },
    { id: "thread.undo", title: "Undo", enabled: () => lastUndo() !== null, run: () => void undo() },
    { id: "chat.new", title: "New thread", icon: "square-pen", run: newThread },
    {
      id: "thread.pin",
      get title() {
        return thread()?.pinned ? "Unpin thread" : "Pin thread";
      },
      icon: "pin",
      enabled: inThread,
      run: () => does({ verb: untracked(thread)?.pinned ? "unpin" : "pin" })(),
    },
    {
      id: "thread.settle",
      get title() {
        return thread()?.settled ? "Un-settle thread" : "Settle thread";
      },
      icon: "circle-check",
      keywords: ["done", "reopen"],
      enabled: inThread,
      run: () => does({ verb: untracked(thread)?.settled ? "unsettle" : "settle" })(),
    },
    { id: "thread.snooze", title: "Snooze thread…", icon: "clock", enabled: () => inThread() && !thread()!.settled, run: () => askSnooze([untracked(chatInFront)!]) },
    {
      id: "thread.toggleRead",
      get title() {
        return thread()?.unread ? "Mark thread read" : "Mark thread unread";
      },
      icon: "mail-open",
      enabled: inThread,
      run: () => {
        const chat = untracked(chatInFront)!;
        if (untracked(thread)?.unread) client().markRead(chat);
        else void act([chat], { verb: "markUnread" });
      },
    },
    {
      id: "sidebar.folders",
      get title() {
        return setting("boringSidebarEnabled") ? "Turn off boring sidebar" : "Turn on boring sidebar";
      },
      icon: "folder",
      keywords: ["toggle boring sidebar", "group by project", "project folders"],
      run: () => setSetting("boringSidebarEnabled", !untracked(() => setting("boringSidebarEnabled"))),
    },
    { id: "thread.regenerateTitle", title: "Regenerate thread title", icon: "sparkles", enabled: inThread, run: does({ verb: "retitle" }) },
    { id: "thread.archive", title: "Archive thread", icon: "archive", enabled: () => inThread() && thread()!.status !== "running", run: does({ verb: "archive" }) },
    { id: "thread.delete", title: "Delete thread", icon: "trash-2", enabled: inThread, run: does({ verb: "delete" }) },
  ]);
}
