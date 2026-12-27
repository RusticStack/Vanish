// Tells the servers that the user is at this computer, so that they keep the phone quiet meanwhile.
import { signal, untracked } from "nsh";
import { Live } from "vanish-native";
import { onPhone } from "../ui";

/** Two minutes without use count as gone, so this is often enough. */
const PAUSE = 30_000;
/** False for a while after each use: until then no movement of the mouse is even heard. */
export const awaitsUse = signal(true);

/** The user did something in a window. Windows note the mouse and the keys, fields what is typed into them. */
export function used() {
  if (onPhone() || !untracked(awaitsUse)) return;
  awaitsUse.set(false);
  setTimeout(() => awaitsUse.set(true), PAUSE);
  Live.used();
}
