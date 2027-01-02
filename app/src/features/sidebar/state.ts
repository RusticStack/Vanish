// What the sidebar remembers on this device: what is folded, filtered and selected.
import { batch, cleanup, computed, effect, keymap, signal, Storage, untracked } from "nsh";
import { client, currentChat, draftKey, projectGrouping, route, setting, unsentChats, type ChatRef } from "../../shell/api";
import { placeOfDraft, projectOfDraft } from "../../shell/unsent";
import { onPhone } from "../../ui";
import { rowKey, sidebarData, type Filter, type Options, type ProjectEntry, type WorkspaceRow } from "./data";
import { rowsWillMove } from "./motion";

/** Kept between starts. */
interface View {
  scope: string[];
  hiddenServers: string[];
  workingOpen: boolean;
  snoozedOpen: boolean;
  settledOpen: boolean;
  toggledGroups: string[];
  manualOrder: string[];
  collapsedProjects: string[];
  openedWorkspaces: string[];
  workspaceOrder: string[];
}

const KEY = "vanish.sidebar";
const initial: View = {
  scope: [],
  hiddenServers: [],
  workingOpen: false,
  snoozedOpen: false,
  settledOpen: false,
  toggledGroups: [],
  manualOrder: [],
  collapsedProjects: [],
  openedWorkspaces: [],
  workspaceOrder: [],
};

const view = signal<View>(initial);

function accept(stored: unknown): View {
  if (typeof stored !== "object" || stored === null) return initial;
  const result: Record<string, unknown> = { ...initial };
  for (const [key, fallback] of Object.entries(initial)) {
    const value = (stored as Record<string, unknown>)[key];
    const fits = Array.isArray(fallback)
      ? Array.isArray(value) && value.every((item) => typeof item === "string")
      : typeof value === typeof fallback;
    if (fits) result[key] = value;
  }
  return result as unknown as View;
}

void Storage.getItem(KEY)
  .then((text) => {
    // A choice made before the read finished wins.
    if (text && untracked(view) === initial) view.set(accept(JSON.parse(text)));
  })
  .catch((error) => console.warn("the sidebar's view could not be read", error));

export const viewed = <K extends keyof View>(key: K): View[K] => view()[key];

export function setView(patch: Partial<View>) {
  view.update((all) => ({ ...all, ...patch }));
  void Storage.setItem(KEY, JSON.stringify(untracked(view))).catch((error) => console.warn("the sidebar's view could not be saved", error));
}

const toggled = (list: readonly string[], item: string) =>
  list.includes(item) ? list.filter((other) => other !== item) : [...list, item];

export function toggleGroup(key: string) {
  rowsWillMove();
  setView({ toggledGroups: toggled(untracked(view).toggledGroups, key) });
}

export function toggleProjectFolder(key: string) {
  rowsWillMove();
  setView({ collapsedProjects: toggled(untracked(view).collapsedProjects, key) });
}

/** Explicit choices survive a change of active chat, including the old workspace folds. */
export function toggleWorkspace(row: WorkspaceRow) {
  const now = untracked(view);
  const opened = now.openedWorkspaces.filter((key) => key !== row.workspace);
  const closed = now.toggledGroups.filter((key) => key !== row.collapseKey);
  rowsWillMove();
  setView({
    collapsedProjects: row.collapsed ? now.collapsedProjects.filter((key) => key !== row.project) : now.collapsedProjects,
    openedWorkspaces: row.collapsed ? [...opened, row.workspace] : opened,
    toggledGroups: row.collapsed ? closed : [...closed, row.collapseKey],
  });
}

/** A temporary view. Scope and the user's folds stay intact underneath it. */
export const browse = signal<Filter | "projects" | null>(null);
export const searchRequested = signal(false);
export function showList(which: ReturnType<typeof browse>) {
  clearSelection();
  browse.set(which === untracked(browse) ? null : which);
}

/** Only crossing a width threshold changes the rows. */
export const compactList = signal(false);
export const shortList = signal(false);

// Reads no other row, so that a change of one does not ask all of them.
const folders = () => sidebarData().keys().flatMap((key) => (key.startsWith("folder:") ? (sidebarData().row(key).folder ?? []) : []));

/** What pressing "fold all" does now; null without anything to fold. */
export const foldsAll = (): "fold" | "unfold" | null => {
  const listed = folders();
  return listed.length === 0 ? null : listed.some((folder) => !folder.collapsed) ? "fold" : "unfold";
};

/** Folds every project of the list, or opens them again when all are folded. */
export function foldAll() {
  const folds = untracked(foldsAll) === "fold";
  const listed = untracked(folders).map((folder) => folder.project);
  const others = untracked(view).collapsedProjects.filter((key) => !listed.includes(key));
  rowsWillMove();
  setView({ collapsedProjects: folds ? [...others, ...listed] : others });
}

export const toggleServer = (key: string) => setView({ hiddenServers: toggled(untracked(view).hiddenServers, key) });

/** Shows one project, or with `add` takes it into or out of those shown. */
export function scopeTo(key: string | null, add = false) {
  if (key === null) return setView({ scope: [] });
  setView({ scope: add ? toggled(untracked(view).scope, key) : [key] });
}

/** Projects in the scope that still exist. */
export const scoped = computed((): readonly ProjectEntry[] => {
  const keys = viewed("scope");
  return keys.length === 0 ? [] : sidebarData().projects().filter((project) => keys.includes(project.key));
});

const SETTLED_FIRST = 10;
const SETTLED_MORE = 25;
const settledShown = signal(SETTLED_FIRST);
export const showMoreSettled = () => settledShown.update((count) => count + SETTLED_MORE);

const expanded = signal<readonly string[]>([]);
/** Shows all threads of a workspace, or of a project without any, and then the first few again. */
export const toggleRest = (place: string) => expanded.update((list) => toggled(list, place));

export function toggleShelf(section: "working" | "snoozed" | "settled") {
  rowsWillMove();
  const now = untracked(view);
  if (section === "working") return setView({ workingOpen: !now.workingOpen });
  if (section === "snoozed") return setView({ snoozedOpen: !now.snoozedOpen });
  batch(() => {
    settledShown.set(SETTLED_FIRST);
    setView({ settledOpen: !now.settledOpen });
  });
}

/** The new chat on screen; the first screen is one in the first project. */
function openDraft(): string | null {
  const at = route();
  if (at.name === "draft") return draftKey({ chat: null, ...at });
  const first = at.name === "home" ? client().projects()[0] : undefined;
  return first ? draftKey({ chat: null, server: first.server, projectId: first.id }) : null;
}

const draftOf = ({ key, preview, startedAt }: ReturnType<typeof unsentChats>[number]): Options["drafts"][number] => ({ key, ...projectOfDraft(key), ...placeOfDraft(key), preview, createdAt: startedAt });

/** Keeps the list on the user's choices while the caller lives. */
export function useOptions() {
  let last: ChatRef | null = null;
  const order = () => {
    const value = setting("sidebarProjectSortOrder");
    return value === "manual" ? "manual" : value === "created_at" ? "created" : "updated";
  };
  let lastData: ReturnType<typeof sidebarData> | null = null;
  let lastOptions = "";
  effect(() => {
    const here = currentChat();
    if (here) last = here;
    const showing = browse();
    const options: Options = {
      open: onPhone() && route().name === "home" ? last : here,
      filter: showing === "projects" ? null : showing,
      phone: onPhone(),
      compact: compactList() || shortList(),
      openedWorkspaces: viewed("openedWorkspaces"),
      openDraft: openDraft(),
      scope: scoped().map((project) => project.key),
      hiddenServers: viewed("hiddenServers"),
      workingOpen: viewed("workingOpen"),
      snoozedOpen: viewed("snoozedOpen"),
      settledOpen: viewed("settledOpen"),
      settledShown: settledShown(),
      toggledGroups: viewed("toggledGroups"),
      byProject: setting("sidebarProjectFolders"),
      projectOrder: order(),
      manualOrder: viewed("manualOrder"),
      collapsedProjects: viewed("collapsedProjects"),
      workspaceOrder: viewed("workspaceOrder"),
      expanded: [...expanded()],
      workingShelf: setting("sidebarWorkingShelfEnabled"),
      ...projectGrouping(),
      drafts: unsentChats().map(draftOf),
    };
    const data = sidebarData();
    const serialized = JSON.stringify(options);
    if (data === lastData && serialized === lastOptions) return;
    lastData = data;
    lastOptions = serialized;
    untracked(() => data.setOptions(options));
  });
}

// Selection: rows by key, with the one a range starts from.
const selected = signal<ReadonlySet<string>>(new Set());
let anchor: string | null = null;

export const isSelected = (key: string) => selected().has(key);
export const selectionSize = computed(() => selected().size);

export function clearSelection() {
  anchor = null;
  if (untracked(selected).size > 0) selected.set(new Set());
}

export function toggleSelected(key: string) {
  anchor = key;
  selected.update((keys) => {
    const next = new Set(keys);
    if (!next.delete(key)) next.add(key);
    return next;
  });
}

/** Selects all of these, or none of them when they are all selected. */
export function toggleAllSelected(keys: readonly string[]) {
  selected.update((now) => {
    const next = new Set(now);
    const all = keys.every((key) => next.has(key));
    for (const key of keys) all ? next.delete(key) : next.add(key);
    return next;
  });
}

/** Selects the threads from the last chosen one, else the open one, to `key`. */
export function selectTo(key: string) {
  const open = untracked(currentChat);
  const from = anchor ?? (open ? rowKey(open) : key);
  const data = sidebarData();
  const threads = untracked(() => data.threadRange(from, key));
  if (!threads.length) return;
  anchor = from;
  selected.set(new Set(threads));
}

/** One row of the selection: the menu of it is the menu of all. */
export const firstSelected = () => {
  const data = sidebarData();
  const key = data.keys().find((item) => selected().has(item));
  return key ? data.row(key).thread : null;
};

/** In the order of the list. */
export function selectedChats(): ChatRef[] {
  const keys = untracked(selected);
  const data = sidebarData();
  return untracked(() =>
    data.keys().flatMap((key) => {
      const thread = keys.has(key) ? data.row(key).thread : null;
      return thread ? [{ server: thread.server, thread: thread.thread }] : [];
    }),
  );
}

/** The chats an action on `chat` means: the selection when it is part of it. */
export function chosen(chat: ChatRef): ChatRef[] {
  const keys = untracked(selected);
  return keys.has(rowKey(chat)) && keys.size > 1 ? selectedChats() : [chat];
}

/** Escape ends a selection wherever the focus is, except where it has something else to end. */
export function useSelectionKeys() {
  effect(() => {
    if (selectionSize() > 0) cleanup(keymap.bind("escape", clearSelection, { overFocused: true, when: "always" }));
  });
}

/** The row whose title is being typed. */
export const renaming = signal<string | null>(null);
