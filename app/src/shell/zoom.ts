// Zoom changes the text size: NSH has no window zoom.
import { effect, setFontScale } from "nsh";
import { setSetting, setting, ZOOM } from "./settings";

export function zoomBy(steps: number) {
  setSetting("zoom", Math.min(ZOOM.max, Math.max(ZOOM.min, setting("zoom") + steps * ZOOM.step)));
}

export const resetZoom = () => setSetting("zoom", 100);

export function useZoom() {
  effect(() => {
    const zoom = setting("zoom");
    setFontScale(zoom === 100 ? "system" : zoom / 100);
  });
}
