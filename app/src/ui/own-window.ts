// Where what floats over a window comes up: in the window the user was in when it was asked for.
import { computed, untracked } from "nsh";
import { currentWindow, focusedWindow, windows } from "nsh/desktop";

const MAIN = "main";

/** The id of the window in front. While another app is there, or on a phone, that of the main one. */
export const windowInFront = () => untracked(focusedWindow)?.id ?? MAIN;

/** The window that was in front when `shown` last changed. Reactive. */
export const windowOf = (shown: () => unknown) => computed(() => (shown(), windowInFront()));

/** Tells what belongs to the caller's window. What a closed window left behind goes to the main one. Reactive. */
export function useOwnWindow() {
  const { id, main } = currentWindow();
  return (window: string) => window === id || (main && !windows().some((one) => one.id === window));
}
