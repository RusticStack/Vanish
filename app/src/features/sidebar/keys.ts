// The commands of the open thread and of moving between threads, for the shortcuts, the palette
// and the title's menu.
import { untracked } from "nsh";
import { askPlace, chatInFront, type ChatRef, client, type Command, findThread, modHeld, registerCommands, route, setSetting, setting } from "../../shell/api";
import { onPhone } from "../../ui";
import { openProjectSettings } from "../../shell/project-settings";
import { act, newThreadIn, openDraft, openThread } from "./actions";
import { sidebarData, type Action, type Destination, type MenuState } from "./data";
import { becomeProject, copy, releaseSession, scheduledMoves, threadBeside } from "./menus";
import { askMove } from "./move-dialog";
import { switchRecent, useRecent } from "./recent";
import { askSnooze } from "./snooze-dialog";
import { setQuery } from "./search";
import { browse, clearSelection, foldAll, foldsAll, searchRequested } from "./state";
import { lastUndo, undo, useUndoKeys } from "./undo";

/** Rows show their number while Ctrl rests. */
export const jumpHints = () => setting("sidebarOpen") && modHeld();

/** A thread or an unsent chat; the other rows lead nowhere. */
function openRow(row: Destination | null) {
  if (row?.chat) openThread(row.chat);
  else if (row?.draft) openDraft(row.draft);
}

function jump(number: number) {
  openRow(untracked(() => sidebarData().jump(number)));
}

function step(by: 1 | -1) {
  openRow(untracked(() => sidebarData().step(by === -1)));
}

/** What a menu over the chat in front offers. Asked once for all commands that want to know it now. */
let asked: { chat: ChatRef; state: MenuState | null } | null = null;
function offered(): MenuState | null {
  const chat = chatInFront();
  if (!chat) return null;
  if (asked?.chat !== chat) {
    asked = { chat, state: untracked(() => sidebarData().menu([chat])) };
    void Promise.resolve().then(() => (asked = null));
  }
  return asked.state;
}

/** Things to do with the chat in front that have no keys of their own; the palette lists them. */
function menuCommands(): Command[] {
  const chat = () => untracked(chatInFront)!;
  const inFront = () => {
    const open = chatInFront();
    return open ? findThread(open) : undefined;
  };
  const project = () => inFront()?.projectId;
  return [
    {
      id: "thread.releaseSession", title: "Release session", icon: "cpu",
      keywords: ["idle", "memory", "agent", "RAM"],
      enabled: () => !!offered()?.releaseAfterRun,
      run: () => {
        const run = untracked(offered)?.releaseAfterRun;
        if (run) void releaseSession(chat(), run);
      },
    },
    { id: "thread.ungroup", title: "Remove from group", icon: "ungroup", enabled: () => (offered()?.grouped ?? 0) > 0, run: () => void act([chat()], { verb: "ungroup" }) },
    { id: "thread.move", title: "Move to project…", icon: "folder-input", enabled: () => offered()?.canMove === true && offered()!.running === 0, run: () => askMove(chat()) },
    { id: "thread.moveAway", title: "Continue on another machine…", icon: "monitor-up", enabled: () => offered()?.canMoveAway === true && offered()!.running === 0, run: () => askPlace(chat()) },
    ...scheduledMoves.map(({ id, title, stopFirst }): Command => ({
      id, title, icon: "monitor-up",
      enabled: () => !!offered()?.moveAfterRun,
      run: () => {
        const run = untracked(offered)?.moveAfterRun;
        if (run) askPlace(chat(), { run, stopFirst });
      },
    })),
    { id: "thread.becomeProject", title: "Turn into project", icon: "folder-plus", enabled: () => offered()?.canBecomeProject === true && offered()!.running === 0, run: () => void becomeProject(chat()) },
    { id: "thread.snoozeUntilPullRequest", title: "Snooze until the PR changes", icon: "git-pull-request", enabled: () => offered()?.canSnooze === true && offered()!.untilPullRequest != null && offered()!.snoozed === 0, run: () => void act([chat()], { verb: "snooze", until: untracked(offered)!.untilPullRequest! }) },
    { id: "thread.wake", title: "Wake thread", icon: "alarm-clock-off", enabled: () => (offered()?.snoozed ?? 0) > 0, run: () => void act([chat()], { verb: "wake" }) },
    {
      id: "chat.newOnBranch",
      get title() {
        return `New thread on ${inFront()?.branch ?? "this branch"}`;
      },
      icon: "square-pen",
      enabled: () => inFront()?.branch != null,
      run: () => threadBeside(chat(), untracked(offered)!),
    },
    { id: "thread.copyBranch", title: "Copy branch name", icon: "copy", enabled: () => offered()?.branch != null, run: () => void copy(untracked(offered)!.branch!, "Branch") },
    { id: "thread.copyPath", title: "Copy path", icon: "copy", enabled: () => offered()?.path != null, run: () => void copy(untracked(offered)!.path!, "Path") },
    { id: "thread.copyId", title: "Copy thread ID", icon: "copy", enabled: () => chatInFront() !== null, run: () => void copy(chat().thread, "Thread ID") },
    { id: "project.settings", title: "Project settings", icon: "settings", enabled: () => project() != null, run: () => openProjectSettings(chat().server, untracked(project)!) },
  ];
}

export function useThreadCommands() {
  useUndoKeys();
  useRecent();
  const thread = () => {
    const chat = chatInFront();
    return chat ? findThread(chat) : undefined;
  };
  const inThread = () => thread() !== undefined;
  const does = (action: Action) => () => void act([untracked(chatInFront)!], action);
  const canBrowse = () => !onPhone() && route().name !== "settings";
  const list = (which: ReturnType<typeof browse>) => {
    clearSelection();
    setSetting("sidebarOpen", true);
    if (which) setQuery("");
    browse.set(which);
    if (!which || which === "projects") searchRequested.set(true);
  };
  registerCommands([
    ...Array.from({ length: 9 }, (_, index) => ({ id: `thread.jump.${index + 1}`, run: () => jump(index + 1) })),
    { id: "thread.next", title: "Next thread", run: () => step(1) },
    { id: "thread.previous", title: "Previous thread", run: () => step(-1) },
    { id: "thread.recent.next", title: "Open the previous thread again", icon: "clock", run: () => switchRecent(1) },
    { id: "thread.recent.previous", run: () => switchRecent(-1) },
    { id: "thread.undo", title: "Undo", enabled: () => lastUndo() !== null, run: () => void undo() },
    { id: "chat.new", title: "New thread", icon: "square-pen", run: newThreadIn },
    { id: "sidebar.find", title: "Find projects and chats", icon: "search", enabled: canBrowse, run: () => list(null) },
    { id: "sidebar.projects", title: "Browse all projects", icon: "folder", enabled: canBrowse, run: () => list("projects") },
    { id: "sidebar.history", title: "Browse chat history", icon: "clock", enabled: canBrowse, run: () => list("history") },
    { id: "sidebar.waiting", title: "Show chats waiting for you", icon: "circle-help-filled", enabled: canBrowse, run: () => list("waiting") },
    { id: "sidebar.running", title: "Show running chats", icon: "circle-dashed", enabled: canBrowse, run: () => list("running") },
    { id: "sidebar.failed", title: "Show failed chats", icon: "circle-alert-filled", enabled: canBrowse, run: () => list("failed") },
    { id: "sidebar.unread", title: "Show unread results", icon: "mail", enabled: canBrowse, run: () => list("unread") },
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
        return setting("sidebarProjectFolders") ? "Show threads as one list" : "Show projects as folders";
      },
      icon: "folder-tree",
      keywords: ["group by project", "project folders", "flat list", "boring sidebar"],
      run: () => setSetting("sidebarProjectFolders", !untracked(() => setting("sidebarProjectFolders"))),
    },
    {
      id: "sidebar.foldAll",
      get title() {
        return foldsAll() === "unfold" ? "Unfold all projects" : "Fold all projects";
      },
      icon: "chevrons-down-up",
      keywords: ["collapse", "expand", "project folders"],
      enabled: () => foldsAll() !== null,
      run: foldAll,
    },
    { id: "thread.regenerateTitle", title: "Regenerate thread title", icon: "sparkles", enabled: inThread, run: does({ verb: "retitle" }) },
    { id: "thread.archive", title: "Archive thread", icon: "archive", enabled: () => inThread() && thread()!.status !== "running", run: does({ verb: "archive" }) },
    { id: "thread.delete", title: "Delete thread", icon: "trash-2", enabled: inThread, run: does({ verb: "delete" }) },
    ...menuCommands(),
  ]);
}
