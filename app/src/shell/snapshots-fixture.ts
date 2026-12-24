// Invented windows for tests and pictures. The shortcut is one of the app's own there, so nothing is taken
// from the system.
import { keymap } from "nsh";
import type { SnapShotWay, SnapShotWindow } from "vanish-native";
import type { SnapShotSource } from "./snapshots";

export interface SnapShotScenario {
  way?: SnapShotWay;
  /** Titles by program, the window in front first. */
  windows?: readonly { app: string; title: string }[];
  /** Vanish is in front itself. */
  ownInFront?: boolean;
  /** Shortcuts other programs have. */
  taken?: readonly string[];
  /** What the system says instead of giving a picture. */
  problem?: string;
}

const PICTURE = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="), (char) => char.charCodeAt(0));

export function invented(scenario: SnapShotScenario = {}): SnapShotSource {
  const windows: SnapShotWindow[] = (scenario.windows ?? []).map((window, index) => ({ id: index + 1, ...window }));
  const bound = new Map<string, () => void>();
  return {
    way: async () => scenario.way ?? "window",
    windows: async () => windows,
    take: async (id) => {
      if (scenario.problem) throw new Error(scenario.problem);
      if (scenario.way === "desktop") return { bytes: PICTURE };
      const window = id === null ? (scenario.ownInFront ? undefined : windows[0]) : windows.find((one) => one.id === id);
      return window ? { bytes: PICTURE, window } : null;
    },
    register: async (keys, onPress) => {
      if (scenario.taken?.includes(keys)) return false;
      bound.set(keys, keymap.bind(keys, onPress, { overFocused: true, when: "always", scope: "app" }));
      return true;
    },
    unregister: (keys) => {
      bound.get(keys)?.();
      bound.delete(keys);
    },
  };
}
