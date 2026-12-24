// SnapShots: a shortcut that works in every program puts a picture of the window in front into the message being
// written. Nothing is captured without that press, and the picture is kept nowhere but in the message.
import { effect, signal, untracked } from "nsh";
import { focusedWindow, GlobalShortcut, Window } from "nsh/desktop";
import { Live, SnapShots, type SnapShot, type SnapShotWay, type SnapShotWindow } from "vanish-native";
import { onPhone, toast } from "../ui";
import type { ChatRef } from "./client";
import { registerCommands } from "./commands";
import { draftKey, offerFiles } from "./contexts";
import { hasWindow, popoutInFront } from "./front";
import { attempt } from "./live";
import { leaveUtility } from "./navigation";
import { chatWindowId, focusMain } from "./notify";
import { closePalette, openChoices } from "./Palette";
import { focusRegion } from "./regions";
import { setting } from "./settings";
import { chatTarget } from "./shown";
import { invented } from "./snapshots-fixture";

export interface SnapShotSource {
  way(): Promise<SnapShotWay>;
  /** The windows of other programs, the one in front first. */
  windows(): Promise<readonly SnapShotWindow[]>;
  /** Without an id the window in front; null when that is none of another program, or nothing was chosen. */
  take(id: number | null): Promise<SnapShot | null>;
  register(keys: string, onPress: () => void): Promise<boolean>;
  unregister(keys: string): void;
}

const system: SnapShotSource = {
  way: () => SnapShots.way(),
  windows: () => SnapShots.windows(),
  take: (id) => SnapShots.take(id),
  register: (keys, onPress) => GlobalShortcut.register(keys, onPress),
  unregister: (keys) => GlobalShortcut.unregister(keys),
};

let source = Live.fixtures() ? invented() : system;
/** For tests: before the shell is there. */
export const provideSnapShots = (own: SnapShotSource) => {
  source = own;
};

/** How this computer lets an app capture windows; null until it was asked. */
const way = signal<SnapShotWay | null>(null);
export const snapShotWay = () => way();
export async function askSnapShotWay() {
  if (onPhone()) return;
  way.set(await source.way().catch(() => "none" as const));
}

export type ShortcutState = "checking" | "ready" | "taken";
const state = signal<ShortcutState>("checking");
export const snapShotShortcut = () => state();
/** While a new shortcut is pressed for the setting, the old one must not capture. */
export const recordingShortcut = signal(false);

/** Opens the message the user was last at and gives the key of its draft. */
function openMessage(popped: ChatRef | null): string {
  if (popped) {
    Window.get(chatWindowId(popped))?.focus();
    return draftKey({ chat: popped, server: popped.server, projectId: null });
  }
  closePalette();
  if (!untracked(chatTarget)) leaveUtility();
  const place = untracked(chatTarget)!;
  const own = place.chat && Window.get(chatWindowId(place.chat));
  if (own) own.focus();
  else {
    focusMain();
    focusRegion("composer");
  }
  return draftKey(place);
}

/** Call once in the main window. */
export function useSnapShots() {
  if (onPhone()) return;
  let popped: ChatRef | null = null;
  effect(() => {
    if (focusedWindow()) popped = popoutInFront();
  });

  const give = ({ bytes, window }: SnapShot) => {
    const takenAt = new Date().toISOString();
    const shown = window ? { app: window.app, title: window.title, takenAt } : undefined;
    const key = openMessage(popped && untracked(() => hasWindow(popped!)) ? popped : null);
    offerFiles(key, [{ name: `window-${takenAt.replaceAll(":", "-")}.png`, bytes, window: shown }]);
  };

  let busy = false;
  const capture = async (work: () => Promise<void>) => {
    if (busy) return;
    busy = true;
    if (!(await attempt("SnapShot failed", work()))) focusMain();
    busy = false;
  };
  const take = async (id: number | null) => {
    const shot = await source.take(id);
    if (shot) give(shot);
    else if (id === null && untracked(way) === "window") await choose();
  };
  const choose = async () => {
    const windows = await source.windows();
    focusMain();
    if (windows.length === 0) return void toast({ type: "info", title: "No other window is open", description: "Open the window you want to capture, then try again." });
    openChoices({
      placeholder: "Choose a window to capture…",
      items: () => windows.map(({ id, app, title }) => ({ id: String(id), label: title || app, detail: title ? app : undefined, icon: "app-window", group: "Windows" })),
      choose: (id) => void capture(() => take(Number(id))),
    });
  };

  effect(() => {
    if (!setting("snapShotEnabled")) return;
    const keys = setting("snapShotShortcut");
    if (keys === "" || recordingShortcut()) return;
    let over = false;
    state.set("checking");
    void untracked(askSnapShotWay)
      .then(() => !over && untracked(way) !== "none" && source.register(keys, () => void capture(() => take(null))))
      .catch(() => false)
      .then((held) => {
        if (!over) state.set(held ? "ready" : "taken");
      });
    return () => {
      over = true;
      source.unregister(keys);
    };
  });

  registerCommands([
    {
      id: "snapshot.take",
      title: "Take a SnapShot of a window…",
      icon: "camera",
      keywords: ["screenshot", "capture", "picture"],
      enabled: () => setting("snapShotEnabled") && way() !== null && way() !== "none",
      run: () => void capture(() => (untracked(way) === "window" ? choose() : take(null))),
    },
  ]);
}
