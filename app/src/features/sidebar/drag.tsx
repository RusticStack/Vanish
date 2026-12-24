// Dragging a thread or a group: to another place, another section, or into a group; and a
// project to another place. Rust says what a drop there means; a row draws the line where it
// would land.
import { signal, untracked, View } from "nsh";
import { attempt, setting, type ChatRef } from "../../shell/api";
import { sidebarData, type DropTarget } from "./data";
import { askMove } from "./move-dialog";
import { setView } from "./state";

interface Hover {
  dragged: string;
  over: string;
  lower: boolean;
  /** The key the line is drawn before; null at the end of the section. */
  before: string | null;
  verb: DropTarget["verb"];
}

const hover = signal<Hover | null>(null);
/** The folder a dragged thread would move to. */
const into = signal<string | null>(null);
export const takes = (key: string) => into() === key;

/** Something is held over the list. */
export const dragging = () => hover() !== null || into() !== null;

/** Where the line is drawn on a row, if on this one. */
function edge(key: string): "before" | "after" | null {
  const at = hover();
  if (!at) return null;
  if (at.before !== null) return at.before === key ? "before" : null;
  return at.over === key ? "after" : null;
}

export function DropLine(props: { id: string }) {
  return (
    <If when={edge(props.id)}>
      {(side) => <View class={side() === "before" ? "absolute -top-0.5 left-1 right-1 h-0.5 rounded-full bg-primary" : "absolute -bottom-0.5 left-1 right-1 h-0.5 rounded-full bg-primary"} />}
    </If>
  );
}

const failures: Record<DropTarget["verb"], string> = {
  none: "Failed to reorder threads",
  pin: "Failed to pin thread",
  unpin: "Failed to unpin thread",
  settle: "Failed to settle thread",
  unsettle: "Failed to un-settle thread",
  wake: "Failed to wake thread",
};

interface Way {
  /** Where a drop would land; null where it means nothing. */
  land(dragged: string, over: string, lower: boolean): { before: string | null; verb: DropTarget["verb"] } | null;
  drop(at: Hover): void;
}

const isKey = (value: unknown): value is string => typeof value === "string";
const isFolder = (key: string) => untracked(() => sidebarData().row(key)).kind === "folder";

function drag(key: () => string, folder: boolean, way: Way) {
  return {
    get dragValue() {
      return key();
    },
    canDrop: (value: unknown) => isKey(value) && value !== key() && isFolder(value) === folder,
    onDragOver: (event: { value: unknown; y: number; height: number }) => {
      if (!isKey(event.value)) return;
      const lower = event.y > event.height / 2;
      const now = untracked(hover);
      // The pointer moves far more often than the place it means.
      if (now?.over === key() && now.lower === lower && now.dragged === event.value) return;
      const place = way.land(event.value, key(), lower);
      hover.set(place && { dragged: event.value, over: key(), lower, ...place });
    },
    onDragLeave: () => {
      if (untracked(hover)?.over === key()) hover.set(null);
    },
    onDrop: () => {
      const at = untracked(hover);
      hover.set(null);
      if (at) way.drop(at);
    },
  };
}

const threads: Way = {
  land(dragged, over, lower) {
    const target = sidebarData().dropTarget(dragged, over, lower);
    return target && { before: target.before ?? null, verb: target.verb };
  },
  drop: (at) => void attempt(failures[at.verb], sidebarData().drop(at.dragged, at.over, at.lower)),
};

const projects: Way = {
  land: (dragged, over, lower) => (sidebarData().dropProject(dragged, over, lower) ? { before: lower ? null : over, verb: "none" } : null),
  drop: (at) => {
    const order = sidebarData().dropProject(at.dragged, at.over, at.lower);
    if (order) setView({ manualOrder: order });
  },
};

/** The drag props of a thread or a group. */
export const rowDrag = (key: () => string) => drag(key, false, threads);

/** The thread of a dragged row, if the project of `folder` can take it. */
function movable(dragged: unknown, folder: string): ChatRef | null {
  if (!isKey(dragged)) return null;
  return untracked(() => {
    const thread = sidebarData().row(dragged).thread;
    const project = sidebarData().row(folder).folder?.project;
    if (!thread || !project || thread.project === project) return null;
    const chat = { server: thread.server, thread: thread.thread };
    const known = sidebarData().project(project)?.members.some((member) => member.server === chat.server);
    const menu = known ? sidebarData().menu([chat]) : null;
    return menu?.canMove && menu.running === 0 ? chat : null;
  });
}

/** The drag props of a project. Its place changes only in the manual order; a thread dropped on it
 *  moves there, after a question. */
export function folderDrag(key: () => string) {
  const sorted = drag(key, true, projects);
  const isManual = () => untracked(() => setting("sidebarProjectSortOrder")) === "manual";
  return {
    get dragValue() {
      return isManual() ? key() : undefined;
    },
    canDrop: (value: unknown) => (isManual() && sorted.canDrop(value)) || movable(value, key()) !== null,
    onDragOver: (event: { value: unknown; y: number; height: number }) => {
      if (isKey(event.value) && !isFolder(event.value)) into.set(key());
      else sorted.onDragOver(event);
    },
    onDragLeave: () => {
      if (untracked(into) === key()) into.set(null);
      sorted.onDragLeave();
    },
    onDrop: (event: { value: unknown }) => {
      if (untracked(into) !== key()) return sorted.onDrop();
      into.set(null);
      const chat = movable(event.value, key());
      if (chat) askMove(chat, untracked(() => sidebarData().row(key()).folder?.project ?? null));
    },
  };
}
