// The width of the sidebar. Dragged well below its smallest it goes away; two presses on its edge
// give it back the usual width.
import { signal, untracked } from "nsh";
import type { ResizeHandleState } from "nsh/base";
import { deviceDefaults, setSetting, setting } from "./settings";

export const SIDEBAR_MIN = 208;
/** How far a drag can go, so that it can be let go below the smallest. */
const DRAG_MIN = 96;
const HIDES_BELOW = 160;
const DOUBLE_PRESS = 400;

/** How far the pointer has gone with the edge. */
const edge = signal<ResizeHandleState>("idle");
/** Its width while it is dragged. */
const dragged = signal<number | null>(null);
let pressedAt = 0;

export const sidebarWidth = () => dragged() ?? setting("sidebarWidth");
export const sidebarLeast = () => (edge() === "idle" ? SIDEBAR_MIN : DRAG_MIN);

function settle(width: number) {
  dragged.set(null);
  if (width < HIDES_BELOW) setSetting("sidebarOpen", false);
  else setSetting("sidebarWidth", Math.max(SIDEBAR_MIN, width));
}

export function sidebarResized(width: number) {
  if (untracked(edge) === "dragging") dragged.set(width);
  else settle(width);
}

export function sidebarEdge(next: ResizeHandleState) {
  const before = untracked(edge);
  if (next === before) return;
  edge.set(next);
  if (next === "pressed") {
    const now = Date.now();
    if (now - pressedAt < DOUBLE_PRESS) setSetting("sidebarWidth", deviceDefaults.sidebarWidth);
    pressedAt = now;
  } else if (next === "dragging") {
    pressedAt = 0;
  } else if (before === "dragging") {
    const width = untracked(dragged);
    if (width !== null) settle(width);
  }
}
