// Whether the shortcut key (Ctrl) is held by itself, when lists show their number shortcuts, and
// whether Shift is.
import { effect, lifecycle, signal, type KeyEvent } from "nsh";

// A shortcut is over before this; only a key that rests shows the hints.
const REST = 200;

const held = signal(false);
const shift = signal(false);
const control = signal(false);
let timer: number | null = null;

function release() {
  if (timer !== null) clearTimeout(timer);
  timer = null;
  held.set(false);
}

export const modHeld = () => held();
/** For presses, which do not say which keys were down. */
export const shiftHeld = () => shift();
export const controlHeld = () => control();

/** A window that loses the focus hears no release. */
export function useHeldKeys() {
  effect(() => {
    if (lifecycle() === "active") return;
    release();
    shift.set(false);
    control.set(false);
  });
}

/** For the window's root view, which hears the keys of everything in it. */
export const heldKeys = {
  onKeyDown: (event: KeyEvent) => {
    if (event.key === "Shift") shift.set(true);
    if (event.key === "Control") control.set(true);
    if (event.key !== "Control") return release();
    if (event.repeat || timer !== null) return;
    timer = setTimeout(() => held.set(true), REST);
  },
  onKeyUp: (event: KeyEvent) => {
    if (event.key === "Shift") shift.set(false);
    if (event.key !== "Control") return;
    control.set(false);
    release();
  },
};
