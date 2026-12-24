// Pictures of other programs' windows.
import { page } from "./types";

export const snapshots = page("snapshots", [
  {
    title: "SnapShots",
    entries: [
      {
        id: "snap-shot-enabled",
        title: "SnapShots",
        description: "Capture a window and attach it to the message you're writing.",
        terms: "screenshot picture window screen capture",
        kind: "switch",
        device: "snapShotEnabled",
      },
      {
        id: "snap-shot-shortcut",
        title: "Capture shortcut",
        description: "Captures the window you're using, in any app.",
        terms: "screenshot keys hotkey global",
        kind: "custom",
        device: "snapShotShortcut",
      },
    ],
  },
]);
