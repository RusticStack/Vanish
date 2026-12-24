// A phone's app that nobody looks at for a while lets go of what it drew.
import { effect, lifecycle, signal } from "nsh";

/** Coming back sooner finds everything as it was. android/memory.rs waits for it. */
const LONG = 5 * 60_000;

/** The app has been out of sight for long. What it drew is made again when it shows. */
export const longAway = signal(false);

export function useLongAway() {
  effect(() => {
    if (lifecycle() !== "background") return longAway.set(false);
    const timer = setTimeout(() => longAway.set(true), LONG);
    return () => clearTimeout(timer);
  });
}
