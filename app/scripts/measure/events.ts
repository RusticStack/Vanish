// Only the measurement copy imports this file. A frame estimate counts if the same
// revision is still drawn in the viewport, with neither intro nor setup over it.
import { cleanup, effect, signal, type ListRef, type ViewRef } from "nsh";
import type { EditorRef } from "nsh/base";
import { Diagnostics } from "vanish-native";

// copy.mjs replaces this with the revision from the measurement-only native binding.
const revision: string = "";
const liveTitle = revision ? `Launch ${revision}` : "Fix the login redirect 0";
export const uncovered = signal(false);
export const viewport = signal<ListRef | null>(null);

function drawn(check: (current: () => boolean) => Promise<void>) {
  let current = true;
  let frame = requestAnimationFrame(() => {
    frame = requestAnimationFrame(() => {
      if (current) void check(() => current);
    });
  });
  cleanup(() => {
    current = false;
    cancelAnimationFrame(frame);
  });
}

let listed = false;
let matched = false;
let live = false;
export function measuredRow<T extends { ref(view: ViewRef): void }>(title: () => string, placed: T) {
  const cell = signal<ViewRef | null>(null);
  effect(() => {
    if (live || !uncovered()) return;
    const text = title();
    const row = cell();
    const list = viewport();
    if (!row || !list || (text !== liveTitle && text !== "Launch 0")) return;
    if (!matched) {
      matched = true;
      Diagnostics.note(`showing ${text}, expecting ${liveTitle}`);
    }
    drawn(async (current) => {
      const [place, box] = await Promise.all([row.measure(), list.measure()]);
      if (!current() || !place || !box || place.bounds.size.width <= 0 || place.bounds.size.height <= 0) return;
      const top = place.pagePosition.y - box.pagePosition.y;
      if (top < 0 || top + place.bounds.size.height > box.bounds.size.height) return;
      if (!listed) Diagnostics.note("list on screen");
      listed = true;
      if (!live && text === liveTitle) {
        live = true;
        Diagnostics.note("live title on screen");
      }
    });
  });
  return { ...placed, ref: (view: ViewRef) => { placed.ref(view); cell.set(view); } };
}

// Use the editor's insertion path, without focusing the window or sending a system keystroke.
let typed = false;
export function measuredInput(field: () => EditorRef | undefined, text: () => string, writable: () => boolean) {
  const placed = signal(false);
  const accepted = signal(false);
  effect(() => {
    if (!revision || revision === "0" || typed || !placed() || !uncovered() || !writable()) return;
    const editor = field();
    if (!editor) return;
    if (!accepted()) {
      if (text() === "") {
        Diagnostics.note("insert in the visible editor");
        editor.insert("v");
      }
      return;
    }
    drawn(async (current) => {
      const visible = await editor.visibleRange();
      if (!current() || text() !== "v" || visible.start.line !== 0 || typed) return;
      typed = true;
      Diagnostics.note("input on screen");
    });
  });
  return { placed: placed.set, accepted: () => accepted.set(text() === "v") };
}
