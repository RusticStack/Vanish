// The menus of a thread, a group and a project folder. They read their state when they open.
import { Clipboard, untracked } from "nsh";
import { attempt, chatKey, draftKey, findThread, prompt, setting, shortcutFor, type ChatRef } from "../../shell/api";
import { setDraftGroup } from "../../shell/draft-group";
import { setWorkspaceChoice } from "../../shell/git";
import { commandEntry } from "../../shell/menu";
import { askPlace } from "../../shell/moved";
import { popOut } from "../../shell/popout";
import { openProjectSettings } from "../../shell/project-settings";
import { onPhone, toast, type MenuEntry } from "../../ui";
import { act, agreed, carryOut, startThread } from "./actions";
import { rowKey, sidebarData, type DraftRow, type FolderRow, type GroupRow, type GroupVerb, type MenuState, type ProjectEntry, type ThreadRow, type Verb } from "./data";
import { askGroup } from "./group-dialog";
import { askMove } from "./move-dialog";
import { askSnooze } from "./snooze-dialog";
import { chosen, renaming, toggleGroup, toggleSelected } from "./state";

export async function copy(text: string, what: string) {
  const written = await Clipboard.writeText(text).catch(() => "failed" as const);
  if (written === "failed") toast({ type: "error", title: `Could not copy the ${what.toLowerCase()}` });
  else toast({ type: "success", title: `${what} copied`, timeout: 2000 });
}

const times = (label: string, count: number) => (count > 1 ? `${label} (${count})` : label);

function snoozeChoices(chats: ChatRef[], snooze: (until: number) => void): MenuEntry[] {
  const untilPullRequest = untracked(() => sidebarData().menu(chats))?.untilPullRequest;
  return [
    ...sidebarData()
      .snoozePresets(chats[0]!.server)
      .map((preset): MenuEntry => ({ label: preset.label, shortcut: preset.when, onSelect: () => snooze(preset.until) })),
    untilPullRequest != null && { label: "Until the PR changes", icon: "git-pull-request", onSelect: () => snooze(untilPullRequest) },
  ];
}

export function snoozeEntries(chats: ChatRef[], woke = false): MenuEntry[] {
  return [
    woke && { label: "Dismiss Woke notification", icon: "check", onSelect: () => void act(chats, { verb: "dismissWoke" }) },
    woke && "separator",
    ...snoozeChoices(chats, (until) => void act(chats, { verb: "snooze", until })),
    "separator",
    { label: "Custom…", icon: "calendar", onSelect: () => askSnooze(chats) },
  ];
}

/** In the row itself, or where a finger has more room. */
async function rename(chat: ChatRef, title: string) {
  if (!onPhone()) return void renaming.set(rowKey(chat));
  const next = await prompt({ title: "Rename thread", label: "Thread name", value: title, confirmLabel: "Rename" });
  if (next) await act([chat], { verb: "rename", title: next });
}

async function newGroup(chats: ChatRef[]) {
  const name = await prompt({ title: "New group", label: "Name", confirmLabel: "Create" });
  if (!name) return;
  // A name that is there already means that group.
  const same = untracked(() => sidebarData().menu(chats)?.groups)?.find((group) => group.name.toLowerCase() === name.trim().toLowerCase());
  await act(chats, same ? { verb: "group", group: same.id } : { verb: "group", name });
}

function groupItems(chats: ChatRef[], state: MenuState): MenuEntry[] {
  const offered = state.groups ?? [];
  return [
    ...offered.map((group): MenuEntry => ({ label: group.name, onSelect: () => void act(chats, { verb: "group", group: group.id }) })),
    offered.length > 0 && "separator",
    { label: "New group…", icon: "plus", onSelect: () => void newGroup(chats) },
  ];
}

/** What only one thread offers to copy. */
const copyEntries = (chat: ChatRef, state: MenuState): MenuEntry[] => [
  { label: "Copy link", icon: "link", onSelect: () => void copy(`vanish://thread/${chatKey(chat)}`, "Link") },
  { label: "Copy other", icon: "copy", items: [
    { label: "Thread ID", onSelect: () => void copy(chat.thread, "Thread ID") },
    state.branch != null && { label: "Branch", onSelect: () => void copy(state.branch!, "Branch") },
    state.path != null && { label: "Path", onSelect: () => void copy(state.path!, "Path") },
  ] },
];

export const becomeProject = (chat: ChatRef) => attempt("Could not make a project", sidebarData().becomeProject(chat));

/** A new chat in the folder and on the branch of this one. */
export function threadBeside(chat: ChatRef, state: MenuState) {
  const projectId = untracked(() => findThread(chat))?.projectId ?? null;
  startThread(chat.server, projectId, () =>
    setWorkspaceChoice(chat.server, projectId, { mode: "local", branch: state.branch ?? null, worktreePath: state.worktree ?? null, startFromOrigin: false }),
  );
}

/** The menu of the chat on screen, at its title. It has more than its row in the list. */
export function chatEntries(chat: ChatRef, rename: () => void): MenuEntry[] {
  const chats = [chat];
  const state = untracked(() => sidebarData().menu(chats));
  if (!state) return [];
  const { pinned, settled, snoozed, grouped } = state;
  const running = state.running > 0;
  const project = untracked(() => findThread(chat))?.projectId;
  return [
    commandEntry("chat.find", "Find in thread"),
    setting("threadPopoutWindowsEnabled") && { label: "Pop out into window", icon: "app-window", keys: shortcutFor("thread.popout"), onSelect: () => popOut(chat) },
    state.branch != null && { label: `New thread on ${state.branch}`, icon: "square-pen", onSelect: () => threadBeside(chat, state) },
    { label: pinned ? "Unpin thread" : "Pin thread", icon: pinned ? "pin-off" : "pin", keys: shortcutFor("thread.pin"), onSelect: () => void act(chats, { verb: pinned ? "unpin" : "pin" }) },
    { label: settled ? "Un-settle thread" : "Settle thread", icon: settled ? "undo-2" : "circle-check", keys: shortcutFor("thread.settle"), onSelect: () => void act(chats, { verb: settled ? "unsettle" : "settle" }) },
    snoozed
      ? { label: "Wake thread", icon: "alarm-clock-off", onSelect: () => void act(chats, { verb: "wake" }) }
      : state.canSnooze && { label: "Snooze", icon: "clock", items: snoozeEntries(chats) },
    state.groups != null && { label: grouped ? "Move to group" : "Add to group", icon: "folder-input", items: groupItems(chats, state) },
    grouped > 0 && { label: "Remove from group", icon: "ungroup", onSelect: () => void act(chats, { verb: "ungroup" }) },
    "separator",
    { label: "Rename thread", icon: "pencil", keys: shortcutFor("thread.rename"), onSelect: rename },
    { label: state.retitling > 0 ? "Regenerating…" : "Regenerate title", icon: "sparkles", disabled: state.retitling > 0, onSelect: () => void act(chats, { verb: "retitle" }) },
    state.canMarkUnread > 0 && { label: "Mark unread", icon: "mail-open", onSelect: () => void act(chats, { verb: "markUnread" }) },
    state.canMove && { label: "Move to project…", icon: "folder", disabled: running, onSelect: () => askMove(chat) },
    state.canMoveAway && { label: "Continue on another machine…", icon: "monitor-up", disabled: running, onSelect: () => askPlace(chat) },
    state.canBecomeProject && { label: "Turn into project", icon: "folder-plus", disabled: running, onSelect: () => void becomeProject(chat) },
    { label: "Auto-settle behavior", icon: "timer", items: [
      { label: "Follow settings", checked: state.autoSettles, onSelect: () => void act(chats, { verb: "autoSettle" }) },
      { label: "Never", checked: !state.autoSettles, onSelect: () => void act(chats, { verb: "neverSettle" }) },
    ] },
    "separator",
    ...copyEntries(chat, state),
    project != null && { label: "Project settings", icon: "settings", onSelect: () => openProjectSettings(chat.server, project) },
    "separator",
    { label: "Archive thread", icon: "archive", disabled: running, onSelect: () => void act(chats, { verb: "archive" }) },
    { label: setting("confirmThreadDelete") ? "Delete…" : "Delete", icon: "trash-2", destructive: true, onSelect: () => void act(chats, { verb: "delete" }) },
  ];
}

export function threadEntries(row: ThreadRow): MenuEntry[] {
  const chat = { server: row.server, thread: row.thread };
  const chats = chosen(chat);
  const state = untracked(() => sidebarData().menu(chats));
  if (!state) return [];
  const many = state.count > 1;
  const pinned = state.pinned === state.count;
  const settled = state.settled === state.count;
  const snoozed = state.snoozed === state.count;
  return [
    { label: times(pinned ? "Unpin" : "Pin", state.count), icon: pinned ? "pin-off" : "pin", keys: many ? undefined : shortcutFor("thread.pin"), onSelect: () => void act(chats, { verb: pinned ? "unpin" : "pin" }) },
    state.canSnooze && !snoozed && { label: times("Snooze", state.count), icon: "clock", items: snoozeEntries(chats, row.status === "woke") },
    snoozed
      ? { label: times("Wake", state.count), icon: "alarm-clock-off", onSelect: () => void act(chats, { verb: "wake" }) }
      : { label: times(settled ? "Un-settle" : "Settle", state.count), icon: settled ? "undo-2" : "circle-check", keys: many ? undefined : shortcutFor("thread.settle"), onSelect: () => void act(chats, { verb: settled ? "unsettle" : "settle" }) },
    state.canMarkUnread > 0 && { label: times("Mark unread", state.count), icon: "mail-open", onSelect: () => void act(chats, { verb: "markUnread" }) },
    "separator",
    // With a mouse this is a click with Ctrl or Shift.
    !many && onPhone() && { label: "Select", icon: "list-checks", onSelect: () => toggleSelected(rowKey(chat)) },
    !many && { label: "Rename…", icon: "pencil", keys: shortcutFor("thread.rename"), onSelect: () => void rename(chat, row.title) },
    { label: state.retitling > 0 ? "Regenerating…" : times("Regenerate title", state.count), icon: "sparkles", disabled: state.retitling > 0, onSelect: () => void act(chats, { verb: "retitle" }) },
    state.groups != null && { label: state.grouped > 0 ? "Move to group" : "Add to group", icon: "folder-input", items: groupItems(chats, state) },
    state.grouped > 0 && { label: "Remove from group", icon: "ungroup", onSelect: () => void act(chats, { verb: "ungroup" }) },
    state.canMove && { label: "Move to project…", icon: "folder", disabled: state.running > 0, onSelect: () => askMove(chat) },
    state.canMoveAway && { label: "Continue on another machine…", icon: "monitor-up", disabled: state.running > 0, onSelect: () => askPlace(chat) },
    state.canBecomeProject && { label: "Turn into project", icon: "folder-plus", disabled: state.running > 0, onSelect: () => void becomeProject(chat) },
    "separator",
    !many && !onPhone() && setting("threadPopoutWindowsEnabled") && { label: "Pop out", icon: "app-window", onSelect: () => popOut(chat) },
    ...(many ? [] : copyEntries(chat, state)),
    { label: times("Archive", state.count), icon: "archive", disabled: state.running > 0, onSelect: () => void act(chats, { verb: "archive" }) },
    { label: times(setting("confirmThreadDelete") || many ? "Delete…" : "Delete", state.count), icon: "trash-2", destructive: true, onSelect: () => void act(chats, { verb: "delete" }) },
  ];
}

const groupFailures: Record<GroupVerb, string> = {
  pin: "Failed to pin group",
  settle: "Failed to settle group",
  snooze: "Failed to snooze group",
  wake: "Failed to wake group",
  dissolve: "Failed to ungroup threads",
};

async function actGroup(key: string, row: GroupRow, verb: GroupVerb, until: number | null = null) {
  const { members, section } = row;
  // Pinning a pinned group and settling a settled one take it back.
  const does: Record<GroupVerb, Verb | null> = {
    pin: section === "pinned" ? "unpin" : "pin",
    settle: section === "settled" ? "unsettle" : "settle",
    snooze: "snooze",
    wake: "wake",
    dissolve: null,
  };
  if (does[verb] === "unpin" && !(await agreed(members, "unpin"))) return;
  await carryOut(members, does[verb], (step) => sidebarData().runGroup(key, verb, until, step), groupFailures[verb]);
}

/** `key` is the key of the heading's row. */
export function groupEntries(key: string, row: GroupRow): MenuEntry[] {
  const pinned = row.section === "pinned";
  const snoozed = row.section === "snoozed";
  const settled = row.section === "settled";
  const chats = row.members;
  const places = untracked(() => placesOf(row));
  return [
    !snoozed && !settled && { label: pinned ? "Unpin group" : "Pin group", icon: pinned ? "pin-off" : "pin", onSelect: () => void actGroup(key, row, "pin") },
    snoozed && { label: "Wake", icon: "alarm-clock-off", onSelect: () => void actGroup(key, row, "wake") },
    untracked(() => sidebarData().canSnoozeGroup(key)) && { label: "Snooze group", icon: "clock", items: snoozeChoices(chats, (until) => void actGroup(key, row, "snooze", until)) },
    !snoozed && { label: settled ? "Un-settle group" : "Settle group", icon: settled ? "undo-2" : "circle-check", onSelect: () => void actGroup(key, row, "settle") },
    "separator",
    places.length > 1
      ? { label: "New thread in group", icon: "square-pen", items: places.map((place) => ({ label: place.label, onSelect: place.start })) }
      : places.length === 1 && { label: "New thread in group", icon: "square-pen", onSelect: places[0]!.start },
    { label: "Edit group…", icon: "pencil", onSelect: () => askGroup(key, row) },
    { label: row.collapsed ? "Expand" : "Collapse", icon: row.collapsed ? "chevron-down" : "chevron-right", onSelect: () => toggleGroup(row.collapseKey) },
    { label: "Ungroup threads", icon: "ungroup", onSelect: () => void actGroup(key, row, "dissolve") },
  ];
}

/** The projects of a group's threads, each on its server: where a new thread of it can start. */
function placesOf(row: GroupRow) {
  const found = new Map<string, { label: string; start: () => void }>();
  const several = new Set(row.members.map((chat) => chat.server)).size > 1;
  for (const chat of row.members) {
    const details = sidebarData().details(chat);
    const project = findEntry(details?.project)?.members.find((member) => member.server === chat.server);
    if (!details || !project) continue;
    const key = draftKey({ chat: null, server: project.server, projectId: project.id });
    found.set(key, {
      label: several ? `${details.projectTitle} · ${details.server}` : (details.projectTitle ?? ""),
      start: () => startThread(project.server, project.id, () => setDraftGroup(key, { id: row.group, name: row.name, icon: row.icon })),
    });
  }
  return [...found.values()];
}

export const findEntry = (key: string | null | undefined): ProjectEntry | undefined =>
  key == null ? undefined : sidebarData().project(key);

export function threadIn(project: ProjectEntry) {
  const member = project.members[0];
  if (member) startThread(member.server, member.id);
}

export function projectSettings(project: ProjectEntry) {
  const member = project.members[0];
  if (member) openProjectSettings(member.server, member.id);
}

export const pinProject = (key: string, pinned: boolean) =>
  attempt(pinned ? "Failed to pin project" : "Failed to unpin project", sidebarData().setProjectPinned(key, pinned));

/** What the menu of an unsent chat has for its project. */
export function projectEntries(row: DraftRow): MenuEntry[] {
  const project = untracked(() => findEntry(row.project));
  const member = project?.members.find((member) => member.server === row.server && member.id === row.projectId);
  if (!member) return [];
  return [
    { label: "Project settings", icon: "settings", onSelect: () => openProjectSettings(member.server, member.id) },
    { label: "Copy path", icon: "copy", onSelect: () => void copy(member.path, "Path") },
    "separator",
  ];
}

export function folderEntries(row: FolderRow): MenuEntry[] {
  const project = untracked(() => findEntry(row.project));
  if (!project) return [];
  const path = project.members[0]?.path;
  return [
    { label: "New thread", icon: "square-pen", onSelect: () => threadIn(project) },
    path !== undefined && { label: "Copy path", icon: "copy", onSelect: () => void copy(path, "Path") },
    { label: row.pinned ? "Unpin project" : "Pin project", icon: row.pinned ? "pin-off" : "pin", onSelect: () => void pinProject(row.project, !row.pinned) },
    { label: "Project settings", icon: "settings", onSelect: () => projectSettings(project) },
  ];
}
