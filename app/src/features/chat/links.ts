// Where a link in a message leads.
import { openUrl } from "nsh";
import { ChatLinks, type ChatFileLink } from "vanish-native";
import { openFavorite, openFile } from "../../shell/files";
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

/** `editor` opens a file in the preferred editor, as Ctrl does. */
export function openLink(view: ChatView, url: string, editor = false) {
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
  if (file) openPlace(view, file, editor);
}

export function openPlace(view: ChatView, file: ChatFileLink, editor = false) {
  if (editor) void openFavorite(view.chat, file.path, placeOf(file));
  else void openFile(view.chat, file.path, placeOf(file));
}

/** Another chat, where the setting says; `other` takes the other place. */
export function openChat(view: ChatView, link: { thread: string; title?: string | null; server?: string | null }, side: boolean, other = false) {
  const chat: ChatRef = { server: link.server ?? view.chat?.server ?? "local", thread: link.thread };
  const inPanel = side && (setting("sideThreadOpenTarget") === "panel") !== other;
  if (inPanel) openSurface("thread", { chat, title: link.title ?? "Subagent" });
  else navigate({ name: "chat", chat });
}
