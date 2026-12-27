// Where the rows are on screen: moving the focus between them with the keys, and showing the row
// of the chat that was opened somewhere else.
import { cleanup, effect, keymap, untracked, type ListRef, type ViewRef } from "nsh";
import { currentChat } from "../../shell/api";
import { scrollToNearest } from "../../ui";
import { rowKey, sidebarData, type Row } from "./data";
import { scoped, scopeTo, toggleGroup, toggleProjectFolder, toggleShelf } from "./state";

const views = new Map<string, ViewRef>();
let focused: string | null = null;
let pressed: string | null = null;

/** The user pressed this row: it is under the pointer, and the list stays where it is. */
export const rowPressed = (key: string) => void (pressed = key);

/** The props of a row's button. A row is made once and then shows one line after the other. */
export function placed(id: () => string) {
  let view: ViewRef | null = null;
  effect(() => {
    const key = id();
    if (view) views.set(key, view);
    cleanup(() => {
      if (views.get(key) === view) views.delete(key);
    });
  });
  return {
    ref: (made: ViewRef) => {
      view = made;
      views.set(untracked(id), made);
    },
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
    } else if (chat && scoped().length > 0) {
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

/** Whether `above`, a heading somewhere above `row`, is one that lists it. */
function lists(above: Row, row: Row): boolean {
  if (above.folder || above.shelf) return true;
  if (row.workspace) return row.depth === 2 && above.fold?.kind === "children";
  if (row.fold) return above.workspace != null && (row.fold.kind === "agents" || above.depth === 1);
  if (above.group) return row.thread?.group === above.group.group;
  return above.workspace != null || above.fold != null;
}

/** The heading a row is listed under. */
function parent(keys: readonly string[], at: number): number {
  const row = sidebarData().row(keys[at]!);
  if (row.folder || row.shelf) return -1;
  for (let index = at - 1; index >= 0; index--) {
    const above = sidebarData().row(keys[index]!);
    if (isHead(above) && lists(above, row)) return index;
  }
  return -1;
}

/** Folds or unfolds a heading. False for another row, and when it is that way already. */
function fold(row: Row, open: boolean): boolean {
  const { group, folder, shelf, workspace } = row;
  // The threads of a workspace have a line of their own that folds them, once there are several.
  const folds = workspace ? sidebarData().row(`agents:${workspace.workspace}`).fold : row.fold;
  if (group && group.collapsed === open) toggleGroup(group.collapseKey);
  else if (folder && folder.collapsed === open) toggleProjectFolder(folder.project);
  else if (shelf && shelf.open !== open) toggleShelf(shelf.section);
  else if (folds && folds.collapsed === open) toggleGroup(folds.collapseKey);
  else return false;
  return true;
}

const KEYS = ["up", "down", "left", "right", "home", "end"] as const;
type Key = (typeof KEYS)[number];

function target(key: Key, keys: readonly string[], at: number): number {
  const places = keys.flatMap((id, index) => (["divider", "projects"].includes(sidebarData().row(id).kind) ? [] : [index]));
  const here = places.indexOf(at);
  const row = sidebarData().row(keys[at]!);
  switch (key) {
    case "down": return places[here + 1] ?? at;
    case "up": return places[here - 1] ?? at;
    case "home": return places[0]!;
    case "end": return places.at(-1)!;
    case "right": return fold(row, true) || !isHead(row) ? -1 : (places[here + 1] ?? at);
    case "left": return fold(row, false) ? -1 : parent(keys, at);
  }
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
  const keys = untracked(() => sidebarData().keys());
  const open = untracked(currentChat);
  const index = Math.max(0, open ? keys.indexOf(rowKey(open)) : 0);
  if (keys.length === 0) box.focus();
  else focusRow(box, keys[index]!, index);
}

function go(key: Key, box: ListRef | null) {
  untracked(() => {
    const keys = sidebarData().keys();
    if (!box || keys.length === 0) return;
    const at = focused === null ? -1 : keys.indexOf(focused);
    if (at < 0) return focusRows(box);
    const index = target(key, keys, at);
    if (index >= 0) focusRow(box, keys[index]!, index);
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
