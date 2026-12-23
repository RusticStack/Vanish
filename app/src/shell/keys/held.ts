// Whether the shortcut key (Ctrl) is held by itself: lists then show their number shortcuts.
import { effect, lifecycle, signal, type KeyEvent } from "nsh";

// A shortcut is over before this; only a key that rests shows the hints.
const REST = 200;

const held = signal(false);
let timer: number | null = null;

function release() {
  if (timer !== null) clearTimeout(timer);
  timer = null;
  held.set(false);
}

export const modHeld = () => held();

/** A window that loses the focus hears no release. */
export function useHeldKeys() {
  effect(() => {
    if (lifecycle() !== "active") release();
  });
}

/** For the window's root view, which hears the keys of everything in it. */
export const heldKeys = {
  onKeyDown: (event: KeyEvent) => {
    if (event.key !== "Control") return release();
    if (event.repeat || timer !== null) return;
    timer = setTimeout(() => held.set(true), REST);
  },
  onKeyUp: (event: KeyEvent) => {
    if (event.key === "Control") release();
  },
};
