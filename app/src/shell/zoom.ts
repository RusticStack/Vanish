// Zoom changes the text size: NSH has no window zoom.
import { effect, setFontScale, untracked, type WheelEvent } from "nsh";
import { setSetting, setting, ZOOM } from "./settings";

export function zoomBy(steps: number) {
  setSetting("zoom", Math.min(ZOOM.max, Math.max(ZOOM.min, untracked(() => setting("zoom")) + steps * ZOOM.step)));
}

export const resetZoom = () => setSetting("zoom", 100);

// A touchpad scrolls in points and many times a second: so many are one step.
const POINTS = 60;
let turned = 0;

/** Ctrl and the mouse wheel. */
export function zoomOnWheel({ delta, deltaMode, modifiers }: WheelEvent) {
  if (!modifiers.control || delta.y === 0) {
    turned = 0;
    return;
  }
  if (deltaMode === "lines") return zoomBy(-Math.sign(delta.y));
  turned += delta.y;
  if (Math.abs(turned) < POINTS) return;
  zoomBy(-Math.sign(turned));
  turned = 0;
}

export function useZoom() {
  effect(() => {
    const zoom = setting("zoom");
    setFontScale(zoom === 100 ? "system" : zoom / 100);
  });
}
