// Rows slide to their new places after something the user did. What the servers change by
// themselves moves at once: with many agents at work the list would never rest.
import { effect, LayoutAnimation, reduceMotion, untracked } from "nsh";
import { sidebarData } from "./data";

const DURATION = 180;
/** The list answers a press well within this. */
const SOON = 600;
let pressed = 0;

/** The user does something that moves rows. */
export const rowsWillMove = () => void (pressed = Date.now());

/** For the list, while it is on screen. */
export function useRowMotion() {
  effect(() => {
    sidebarData().keys();
    if (Date.now() - pressed > SOON) return;
    pressed = 0;
    if (untracked(reduceMotion)) return;
    LayoutAnimation.configureNext({
      duration: DURATION,
      create: { type: "easeOut", property: "opacity" },
      update: { type: "easeOut" },
      delete: { type: "easeOut", property: "opacity" },
    });
  });
}
