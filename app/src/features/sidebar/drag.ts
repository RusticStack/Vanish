// Dragging a thread: to another place, another section, or into a group. Rust says what a
// drop there means; a row draws the line where it would land.
import { signal, untracked } from "nsh";
import { toast } from "../../ui";
import { sidebarData, type DropTarget } from "./data";

interface Hover {
  dragged: string;
  over: string;
  target: DropTarget;
}

const hover = signal<Hover | null>(null);

export const dropTarget = () => hover()?.target ?? null;

/** Where the line is drawn on a row, if on this one. */
export function dropEdge(key: string): "before" | "after" | null {
  const at = hover();
  if (!at) return null;
  if (at.target.before !== null) return at.target.before === key ? "before" : null;
  return at.over === key ? "after" : null;
}

const failures: Record<DropTarget["verb"], string> = {
  none: "Failed to reorder threads",
  pin: "Failed to pin thread",
  unpin: "Failed to unpin thread",
  settle: "Failed to settle thread",
  unsettle: "Failed to un-settle thread",
  wake: "Failed to wake thread",
};

const isKey = (value: unknown): value is string => typeof value === "string";

/** The drag props of a row that can be dragged and dropped on. */
export function rowDrag(key: () => string) {
  return {
    get dragValue() {
      return key();
    },
    canDrop: (value: unknown) => isKey(value) && value !== key(),
    onDragOver: (event: { value: unknown; y: number; height: number }) => {
      if (!isKey(event.value)) return;
      const lower = event.y > event.height / 2;
      const target = sidebarData().dropTarget(event.value, key(), lower);
      const now = untracked(hover);
      // The pointer moves far more often than the place it means.
      if (now?.over === key() && now.target.before === target?.before && now.target.section === target?.section) return;
      hover.set(target ? { dragged: event.value, over: key(), target } : null);
    },
    onDragLeave: () => {
      if (untracked(hover)?.over === key()) hover.set(null);
    },
    onDrop: () => {
      const at = untracked(hover);
      hover.set(null);
      if (!at) return;
      sidebarData()
        .drop(at.dragged, at.target)
        .catch((error) => toast({ type: "error", title: failures[at.target.verb], description: error instanceof Error ? error.message : String(error) }));
    },
  };
}
