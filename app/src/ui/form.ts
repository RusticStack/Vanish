// The same controls stand on a desk and in a hand. The phone's are as large as a finger.
import { platform } from "nsh";

let forced = false;

/** For pictures of the phone's screens taken on a PC. Call it before any control loads. */
export function pretendPhone() {
  forced = true;
}

export const onPhone = () => forced || platform.os === "android";

/** Classes that only the phone's controls have. */
export const phone = (classes: string) => (onPhone() ? classes : undefined);
