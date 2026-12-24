// Chats that open beside the one on screen: side chats and the chats of agents.
import type { ChatRef } from "./client";
import { navigate } from "./navigation";
import { openSurface } from "./panels";
import { setting } from "./settings";

export type Place = "panel" | "main";

/** Where a press opens one, as the setting says; with `other` (Ctrl) the other place. */
export const sideThreadPlace = (other = false): Place => ((setting("sideThreadOpenTarget") === "panel") !== other ? "panel" : "main");

export function openSideThread(chat: ChatRef, title: string, place: Place) {
  if (place === "panel") openSurface("thread", { chat, title });
  else navigate({ name: "chat", chat });
}
