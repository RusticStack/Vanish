// Only the measurement copy imports this file. A frame estimate counts if the same
// revision is still drawn in the viewport, with neither intro nor setup over it.
import { cleanup, effect, signal, type ListRef, type ViewRef } from "nsh";
import type { EditorRef } from "nsh/base";
import { Diagnostics, Live, type ChatFeed, type ChatState } from "vanish-native";

// copy.mjs replaces this with the revision from the measurement-only native binding.
const revision: string = "";
const typing = revision === "type-short" || revision === "type-long";
const readyToType = signal(false);
const liveTitle = revision && !typing ? `Launch ${revision}` : "Fix the login redirect 0";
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
let chatLive = false;

function ready() {
  if (!live || !chatLive) return;
  if (typing) readyToType.set(true);
  // Leaving the foreground saves the open chat immediately. Its normal timer takes two minutes.
  if (revision === "0") Live.setVisible(false);
}

// Read the recorded prompt through the same timeline as the open chat, even offline.
export function measuredChat(state: () => ChatState, feed: ChatFeed) {
  let loaded = false;
  effect(() => {
    if (chatLive || !state().loaded) return;
    if (feed.text("1e319acb-d1af-455b-8abc-ebe24b1e95ac") !== "Show me what you can do") return;
    if (!loaded) Diagnostics.note("chat message loaded");
    loaded = true;
    if (state().live) {
      chatLive = true;
      Diagnostics.note("chat synchronized");
      ready();
    }
  });
}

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
        ready();
      }
    });
  });
  return { ...placed, ref: (view: ViewRef) => { placed.ref(view); cell.set(view); } };
}

// One edit in flight. Date.now has millisecond resolution. Keep logs out of the
// measured loop, and check the field's own text again after both frame callbacks.
function edits(editor: EditorRef, text: () => string) {
  const count = 512;
  const accepted: number[] = [];
  const first: number[] = [];
  const second: number[] = [];
  let started = 0;
  let waiting = false;
  let expected = "";
  let inView = 0;
  let warmup = 8;
  function insert() {
    const piece = expected === "" && revision === "type-long" ? "plain **bold** text ".repeat(1000) + "\n" : "v";
    expected += piece;
    waiting = true;
    started = Date.now();
    editor.insert(piece);
  }
  function report(name: string, samples: number[]) {
    samples.sort((a, b) => a - b);
    const at = (p: number) => samples[Math.ceil(p * count) - 1];
    Diagnostics.note(`typing ${name} ${at(0.5)} ${at(0.95)} ${at(0.99)} ${at(1)}`);
  }
  function changed() {
    if (!waiting) return;
    waiting = false;
    const heard = Date.now() - started;
    requestAnimationFrame(() => {
      const elapsed = Date.now() - started;
      requestAnimationFrame(async () => {
        const drawn = Date.now() - started;
        if (text() !== expected || heard < 0 || elapsed < heard || drawn < elapsed) {
          Diagnostics.note("typing finished with a changed draft or clock");
          return;
        }
        const { end } = await editor.visibleRange();
        const offset = await editor.positionToOffset(end);
        if (warmup > 0) warmup--;
        else {
          accepted.push(heard);
          first.push(elapsed);
          second.push(drawn);
          if (offset >= expected.length) inView++;
        }
        if (accepted.length < count) return insert();
        report("accepted", accepted);
        report("first", first);
        report("second", second);
        Diagnostics.note(`typing finished ${count} ${inView} ${expected.length}`);
      });
    });
  }
  requestAnimationFrame(insert);
  return changed;
}

// Use the editor's insertion path, without focusing the window or sending a system keystroke.
let typed = false;
export function measuredInput(field: () => EditorRef | undefined, text: () => string, writable: () => boolean) {
  const placed = signal(false);
  const accepted = signal(false);
  let edited: (() => void) | undefined;
  effect(() => {
    if (!revision || revision === "0" || typed || !placed() || !uncovered() || !writable()) return;
    const editor = field();
    if (!editor) return;
    if (typing) {
      if (readyToType() && text() === "") {
        typed = true;
        edited = edits(editor, text);
      }
      return;
    }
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
  return { placed: placed.set, accepted: () => edited ? edited() : accepted.set(text() === "v") };
}
