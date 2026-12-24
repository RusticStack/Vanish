// The side panels of a chat are pages on a phone: each lies on the chat, or on the one it was
// opened from, and back takes it away.
import { computed, effect, signal, untracked } from "nsh";
import { activateSurface, panel, panelKey, setPanelOpen, type Surface } from "../panels";

export interface SurfacePage {
  name: "surface";
  /** The chat it belongs to. */
  key: string;
  id: string;
}

const trail = signal<readonly SurfacePage[]>([]);

/** The panels over the chat on screen, the one on top last. */
export const surfacePages = computed(() => {
  const key = panelKey();
  return trail().filter((page) => page.key === key);
});

export const surfaceOf = (page: SurfacePage): Surface | undefined => panel().surfaces.find((surface) => surface.id === page.id);

/** Keeps the pages on what the features open and close. */
export function useSurfaces() {
  effect(() => {
    const key = panelKey();
    const { open, active, surfaces } = panel();
    untracked(() => {
      if (key === null) return;
      const there = trail().filter((page) => page.key === key && surfaces.some((surface) => surface.id === page.id));
      if (!open || active === null) return trail.set([]);
      const at = there.findIndex((page) => page.id === active);
      trail.set(at >= 0 ? there.slice(0, at + 1) : [...there, { name: "surface", key, id: active }]);
    });
  });
}

/** Back from the panel on top. */
export function leaveSurface() {
  const under = untracked(surfacePages).at(-2);
  if (under) activateSurface(under.id);
  else setPanelOpen(false);
}
