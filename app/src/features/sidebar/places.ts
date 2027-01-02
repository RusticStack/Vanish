// Where the rows are on screen: moving the focus between them with the keys, and showing the row
// of the chat that was opened somewhere else.
import { cleanup, effect, keymap, untracked, type ListRef, type ViewRef } from "nsh";
import { currentChat } from "../../shell/api";
import { scrollToNearest } from "../../ui";
import { rowKey, sidebarData, type Row } from "./data";
import { browse, scoped, scopeTo, toggleGroup, toggleProjectFolder, toggleShelf, toggleWorkspace } from "./state";

const views = new Map<string, ViewRef>();
let focused: string | null = null;
let pressed: string | null = null;

/** The user pressed this row: it is under the pointer, and the list stays where it is. */
export const rowPressed = (key: string) => void (pressed = key);

/** A virtual row can show several records over its lifetime. */
export function trackRow(rows: Map<string, ViewRef>, id: () => string) {
  let view: ViewRef | null = null;
  effect(() => {
    const key = id();
    if (view) rows.set(key, view);
    cleanup(() => {
      if (rows.get(key) === view) rows.delete(key);
    });
  });
  return (made: ViewRef) => {
    view = made;
    rows.set(untracked(id), made);
  };
}

/** The props of a row's button. */
export function placed(id: () => string) {
  return {
    ref: trackRow(views, id),
    onFocusIn: () => void (focused = untracked(id)),
  };
}

const show = (list: ListRef, key: string, index: number) => scrollToNearest(list, index, views.get(key));

/** Shows the open chat's row once for every chat that is opened, and once when the list appears. */
export function useReveal(list: () => ListRef | null) {
  let wanted: string | null = null;
  const look = () => {
    const at = list();
    const key = wanted;
    if (!at || key === null) return;
    if (pressed === key) {
      wanted = pressed = null;
      return;
    }
    const chat = currentChat();
    const index = sidebarData().keys().indexOf(key);
    if (index >= 0) {
      wanted = null;
      void show(at, key, index);
    } else if (!browse() && chat && scoped().length > 0) {
      const project = sidebarData().details(chat)?.project;
      if (project !== undefined && !scoped().some((entry) => entry.key === project)) scopeTo(null);
    }
  };
  effect(() => {
    const chat = currentChat();
    wanted = chat && rowKey(chat);
    untracked(look);
  });
  effect(() => {
    sidebarData().keys();
    if (wanted !== null) untracked(look);
  });
}

/** Whether other rows are listed under this one. */
const isHead = (row: Row) => row.folder != null || row.shelf != null || row.group != null || row.workspace != null || row.fold != null;

/** Folds or unfolds a heading. False for another row, and when it is that way already. */
function fold(row: Row, open: boolean): boolean {
  const { group, folder, shelf, workspace } = row;
  const folds = row.fold;
  if (group && group.collapsed === open) toggleGroup(group.collapseKey);
  else if (folder && folder.collapsed === open) toggleProjectFolder(folder.project);
  else if (workspace && workspace.collapsed === open && workspace.threads.length) toggleWorkspace(workspace);
  else if (shelf && shelf.open !== open) toggleShelf(shelf.section);
  else if (folds && folds.collapsed === open) toggleGroup(folds.collapseKey);
  else return false;
  return true;
}

const KEYS = ["up", "down", "left", "right", "home", "end"] as const;
type Key = (typeof KEYS)[number];

function target(key: Key, here: string): string | null {
  const data = sidebarData();
  if (key !== "left" && key !== "right") return data.focus(here, key);
  const row = data.row(here);
  if (fold(row, key === "right")) return null;
  if (key === "left") return data.focus(here, "parent");
  return isHead(row) ? data.focus(here, "down") : null;
}

function focusRow(box: ListRef, key: string, index: number) {
  void show(box, key, index).then(() => {
    // A row that was out of sight is made first.
    const view = views.get(key);
    if (view) view.focus();
    else setTimeout(() => views.get(key)?.focus(), 50);
  });
}

/** Gives the focus to the open chat's row, else to the first. */
export function focusRows(box: ListRef) {
  const data = sidebarData();
  const keys = untracked(data.keys);
  const open = untracked(currentChat);
  const key = open && rowKey(open);
  const chosen = key && keys.includes(key) ? key : untracked(() => data.focus("", "home"));
  const at = chosen === null ? -1 : keys.indexOf(chosen);
  if (at < 0) box.focus();
  else focusRow(box, keys[at]!, at);
}

function go(key: Key, box: ListRef | null) {
  untracked(() => {
    const data = sidebarData();
    const keys = data.keys();
    if (!box || keys.length === 0) return;
    if (focused === null || !keys.includes(focused)) return focusRows(box);
    const next = target(key, focused);
    if (next === null) return;
    const index = keys.indexOf(next);
    if (index >= 0) focusRow(box, next, index);
  });
}

/** For the view around the list: the arrow keys go from row to row without opening one. */
export function listKeys(list: () => ListRef | null) {
  let unbind: (() => void) | null = null;
  const release = () => {
    unbind?.();
    unbind = null;
  };
  cleanup(release);
  return {
    onFocusIn: () => {
      unbind ??= keymap.bind(Object.fromEntries(KEYS.map((key) => [key, () => go(key, list())])), { repeat: true });
    },
    onFocusOut: release,
  };
}
