// Where a link in a message leads.
import { openUrl, type AuxClickEvent, type PressEvent } from "nsh";
import { ChatLinks, type ChatFileLink } from "vanish-native";
import { openFavorite, openFile } from "../../shell/files";
import { parseLink } from "../../shell/links";
import { client, navigate, openSurface, setting, type ChatRef } from "../../shell/api";
import { toast, type MenuEntry } from "../../ui";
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

export const serverLabel = (server: string) => client().connections().find((one) => one.server === server)?.label ?? "another environment";

/** A chat that a line or a chip leads to. */
export interface ChatPlace {
  thread: string;
  title?: string | null;
  /** Left out on the server of this chat. */
  server?: string | null;
}

const open = (view: ChatView, link: ChatPlace, inPanel: boolean) => {
  const chat: ChatRef = { server: link.server ?? view.chat?.server ?? "local", thread: link.thread };
  if (inPanel) openSurface("thread", { chat, title: link.title ?? "Subagent" });
  else navigate({ name: "chat", chat });
};

/** Another chat, where the setting says; `other` takes the other place. */
export function openChat(view: ChatView, link: ChatPlace, side: boolean, other = false) {
  open(view, link, side && (setting("sideThreadOpenTarget") === "panel") !== other);
}

/** What a line that leads to a subagent's chat does: Ctrl and the middle button take the other place. */
export const opens = (view: ChatView, link: () => ChatPlace | null, side = true) => {
  if (!link()) return {};
  const other = () => (side ? openChat(view, link()!, true, true) : open(view, link()!, true));
  return {
    onPress: (event: PressEvent) => (event.modifiers.control ? other() : openChat(view, link()!, side)),
    onAuxClick: (event: AuxClickEvent) => {
      if (event.button === "middle") other();
    },
  };
};

/** The menu of such a line. */
export const places = (view: ChatView, link: ChatPlace | null): MenuEntry[] =>
  link
    ? [
        { label: "Open in side panel", icon: "panel-right", onSelect: () => open(view, link, true) },
        { label: "Open in main view", icon: "arrow-up-right", onSelect: () => open(view, link, false) },
      ]
    : [];
