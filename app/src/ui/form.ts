// The same controls stand on a desk and in a hand. The phone's are as large as a finger.
import { effect, platform, signal, windowSize } from "nsh";

let forced = false;

/** For pictures of the phone's screens taken on a PC. Call it before any control loads. */
export function pretendPhone() {
  forced = true;
}

export const onPhone = () => forced || platform.os === "android";

// The desktop's panes need this much in both directions.
const ROOMY = 600;
const roomy = signal(false);

/** Follows the screen, for the root on Android. Only a new width counts: the keyboard takes height. */
export function useForm() {
  let width = 0;
  effect(() => {
    const size = windowSize();
    if (size.width === width) return;
    width = size.width;
    roomy.set(Math.min(size.width, size.height) >= ROOMY);
  });
}

/** One page at a time, as on a phone. A tablet and an unfolded phone show the desktop's panes with controls for a finger. */
export const onePage = () => onPhone() && !roomy();

/** Classes that only the phone's controls have. */
export const phone = (classes: string) => (onPhone() ? classes : undefined);
