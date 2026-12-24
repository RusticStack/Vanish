// Where a link in a message leads.
import { openUrl } from "nsh";
import { ChatLinks, type ChatFileLink } from "vanish-native";
import { openFile } from "../../shell/files";
import { parseLink } from "../../shell/links";
import { navigate, openSurface, setting, type ChatRef } from "../../shell/api";
import { toast } from "../../ui";
import type { ChatView } from "./view";

const safe = /^(https?|mailto|irc|ircs|xmpp):/i;

export async function openWeb(url: string) {
  if (!safe.test(url)) return;
  const opened = (await openUrl(url).catch(() => ({ opened: false }))).opened;
  if (!opened) toast({ type: "error", title: "Unable to open link in browser", description: url });
}

export const placeOf = (file: ChatFileLink | null) => ({ line: file?.line ?? undefined, endLine: file?.endLine ?? undefined, column: file?.column ?? undefined });

export function openLink(view: ChatView, url: string) {
  if (url.startsWith("#")) return;
  if (safe.test(url)) {
    void openWeb(url);
    return;
  }
  const route = parseLink(url);
  if (route) {
    navigate(route);
    return;
  }
  const file = ChatLinks.fileLink(url);
  if (file) void openFile(view.chat, file.path, placeOf(file));
}

/** Another chat of the same server, where the setting says; `other` takes the other place. */
export function openChat(view: ChatView, thread: string, title: string | null | undefined, side: boolean, other = false) {
  const chat: ChatRef = { server: view.chat?.server ?? "local", thread };
  const inPanel = side && (setting("sideThreadOpenTarget") === "panel") !== other;
  if (inPanel) openSurface("thread", { chat, title: title ?? "Subagent" });
  else navigate({ name: "chat", chat });
}
