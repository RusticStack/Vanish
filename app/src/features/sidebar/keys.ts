// The sidebar's shortcuts: jump by number, next and previous thread, undo.
import { untracked } from "nsh";
import { chatKey, currentChat, modHeld, registerCommands, setting, type ChatRef } from "../../shell/api";
import { lastUndo, openThread, undo } from "./actions";
import { sidebarData, type Row } from "./data";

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

export function useSidebarCommands() {
  registerCommands([
    ...Array.from({ length: 9 }, (_, index) => ({ id: `thread.jump.${index + 1}`, run: () => jump(index + 1) })),
    { id: "thread.next", title: "Next thread", run: () => step(1) },
    { id: "thread.previous", title: "Previous thread", run: () => step(-1) },
    { id: "thread.undo", title: "Undo", enabled: () => lastUndo() !== null, run: undo },
  ]);
}
