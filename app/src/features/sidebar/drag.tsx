// Dragging a thread or a group: to another place, another section, or into a group; and a
// project to another place. Rust says what a drop there means; a row draws the line where it
// would land.
import { signal, untracked, View } from "nsh";
import { attempt, setting } from "../../shell/api";
import { sidebarData, type DropTarget } from "./data";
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

/** Something is held over the list. */
export const dragging = () => hover() !== null;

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

/** The drag props of a project; only the manual order can be changed. */
export const folderDrag = (key: () => string) => (untracked(() => setting("sidebarProjectSortOrder")) === "manual" ? drag(key, true, projects) : {});
