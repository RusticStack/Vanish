// The menus of a thread, a group and a project folder. They read their state when they open.
import { Clipboard, untracked } from "nsh";
import { chatKey, navigate, prompt, runCommand, setting, shortcutFor, type ChatRef } from "../../shell/api";
import { toast, type MenuEntry } from "../../ui";
import { act } from "./actions";
import { sidebarData, type FolderRow, type GroupRow, type ProjectEntry, type ThreadRow } from "./data";
import { chosen, renaming, toggleGroup } from "./state";

export async function copy(text: string, what: string) {
  const written = await Clipboard.writeText(text).catch(() => "failed" as const);
  if (written === "failed") toast({ type: "error", title: `Could not copy the ${what.toLowerCase()}` });
  else toast({ type: "success", title: `${what} copied`, timeout: 2000 });
}

const times = (label: string, count: number) => (count > 1 ? `${label} (${count})` : label);

export function snoozeEntries(chats: readonly ChatRef[], woke = false): MenuEntry[] {
  const presets = sidebarData().snoozePresets(chats[0]!.server);
  return [
    woke && { label: "Dismiss Woke notification", icon: "check", onSelect: () => void act(chats, { do: "dismissWoke" }) },
    woke && "separator",
    ...presets.map((preset): MenuEntry => ({
      label: preset.label,
      shortcut: preset.when,
      onSelect: () => void act(chats, { do: "snooze", until: preset.until }),
    })),
    "separator",
    { label: "Custom…", icon: "calendar", onSelect: () => void customSnooze(chats) },
  ];
}

async function customSnooze(chats: readonly ChatRef[]) {
  const text = await prompt({ title: "Snooze", label: "Hours from now", confirmLabel: "Snooze" });
  if (text === null) return;
  const hours = Number(text.replace(",", "."));
  if (!Number.isFinite(hours) || hours <= 0) return void toast({ type: "error", title: "Enter a number of hours, such as 4" });
  await act(chats, { do: "snooze", until: Date.now() + hours * 3_600_000 });
}

async function newGroup(chats: readonly ChatRef[]) {
  const name = await prompt({ title: "New group", label: "Name", confirmLabel: "Create" });
  if (name) await act(chats, { do: "group", id: null, name });
}

export function threadEntries(row: ThreadRow): MenuEntry[] {
  const chat = { server: row.server, thread: row.thread };
  const chats = chosen(chat);
  const state = untracked(() => sidebarData().menu(chats));
  const many = state.count > 1;
  const pinned = state.pinned === state.count;
  const settled = state.settled === state.count;
  const snoozed = state.snoozed === state.count;
  const groups: MenuEntry[] = [
    ...state.groups.map((group): MenuEntry => ({ label: group.name, onSelect: () => void act(chats, { do: "group", id: group.id, name: group.name }) })),
    state.groups.length > 0 && "separator",
    { label: "New group…", icon: "plus", onSelect: () => void newGroup(chats) },
  ];
  return [
    { label: times(pinned ? "Unpin" : "Pin", state.count), icon: pinned ? "pin-off" : "pin", keys: many ? undefined : shortcutFor("thread.pin"), onSelect: () => void act(chats, { do: pinned ? "unpin" : "pin" }) },
    state.canSnooze && !snoozed && { label: times("Snooze", state.count), icon: "clock", items: snoozeEntries(chats, row.status === "woke") },
    snoozed
      ? { label: times("Wake", state.count), icon: "alarm-clock-off", onSelect: () => void act(chats, { do: "wake" }) }
      : { label: times(settled ? "Un-settle" : "Settle", state.count), icon: settled ? "undo-2" : "circle-check", keys: many ? undefined : shortcutFor("thread.settle"), onSelect: () => void act(chats, { do: settled ? "unsettle" : "settle" }) },
    state.canMarkUnread > 0 && { label: times("Mark unread", state.count), icon: "mail-open", onSelect: () => void act(chats, { do: "markUnread" }) },
    "separator",
    !many && { label: "Rename…", icon: "pencil", keys: shortcutFor("thread.rename"), onSelect: () => renaming.set(chatKey(chat)) },
    { label: state.retitling > 0 ? "Regenerating…" : times("Regenerate title", state.count), icon: "sparkles", disabled: state.retitling > 0, onSelect: () => void act(chats, { do: "retitle" }) },
    { label: state.grouped > 0 ? "Move to group" : "Add to group", icon: "folder-input", items: groups },
    state.grouped > 0 && { label: "Remove from group", icon: "ungroup", onSelect: () => void act(chats, { do: "ungroup" }) },
    "separator",
    !many && { label: "Copy", icon: "copy", items: [
      { label: "Thread ID", onSelect: () => void copy(row.thread, "Thread ID") },
      state.branch !== null && { label: "Branch", onSelect: () => void copy(state.branch!, "Branch") },
      state.path !== null && { label: "Path", onSelect: () => void copy(state.path!, "Path") },
    ] },
    { label: times("Archive", state.count), icon: "archive", disabled: state.running > 0, onSelect: () => void act(chats, { do: "archive" }) },
    { label: times(setting("confirmThreadDelete") || many ? "Delete…" : "Delete", state.count), icon: "trash-2", destructive: true, onSelect: () => void act(chats, { do: "delete" }) },
  ];
}

export function groupEntries(row: GroupRow): MenuEntry[] {
  const pinned = row.section === "pinned";
  const snoozed = row.section === "snoozed";
  return [
    { label: pinned ? "Unpin group" : "Pin group", icon: pinned ? "pin-off" : "pin", onSelect: () => void act(row.members, { do: pinned ? "unpin" : "pin" }) },
    snoozed
      ? { label: "Wake", icon: "alarm-clock-off", onSelect: () => void act(row.members, { do: "wake" }) }
      : { label: "Snooze group", icon: "clock", items: snoozeEntries(row.members) },
    row.section !== "settled" && { label: "Settle group", icon: "circle-check", onSelect: () => void act(row.members, { do: "settle" }) },
    "separator",
    { label: "Rename group…", icon: "pencil", onSelect: () => void renameGroup(row) },
    { label: row.collapsed ? "Expand" : "Collapse", icon: row.collapsed ? "chevron-down" : "chevron-right", onSelect: () => toggleGroup(row.collapseKey) },
    { label: "Ungroup threads", icon: "ungroup", onSelect: () => void act(row.members, { do: "ungroup" }) },
  ];
}

async function renameGroup(row: GroupRow) {
  const name = await prompt({ title: "Rename group", label: "Name", value: row.name, confirmLabel: "Rename" });
  if (name && name !== row.name) await act(row.members, { do: "group", id: row.group, name });
}

export const findEntry = (key: string | null): ProjectEntry | undefined =>
  key === null ? undefined : sidebarData().projects().find((project) => project.key === key);

export function draftIn(project: ProjectEntry) {
  const member = project.members[0];
  if (member) navigate({ name: "draft", server: member.server, projectId: member.id });
}

export async function pinProject(key: string, pinned: boolean) {
  try {
    await sidebarData().setProjectPinned(key, pinned);
  } catch (error) {
    toast({ type: "error", title: pinned ? "Failed to pin project" : "Failed to unpin project", description: error instanceof Error ? error.message : String(error) });
  }
}

export function folderEntries(row: FolderRow): MenuEntry[] {
  const project = untracked(() => findEntry(row.project));
  if (!project) return [];
  const path = project.members[0]?.path;
  return [
    { label: "New thread", icon: "square-pen", onSelect: () => draftIn(project) },
    path !== undefined && { label: "Copy path", icon: "copy", onSelect: () => void copy(path, "Path") },
    { label: row.pinned ? "Unpin project" : "Pin project", icon: row.pinned ? "pin-off" : "pin", onSelect: () => void pinProject(row.project, !row.pinned) },
    { label: "Project settings", icon: "settings", onSelect: () => navigate({ name: "settings", page: "projects" }) },
  ];
}

export const addProject = () => void runCommand("project.clone");
