// Where a link in a message leads.
import type { AuxClickEvent, PressEvent } from "nsh";
import { ChatLinks, ChatPulls, type ChatFileLink } from "vanish-native";
import { openDiff, openFavorite, openFile } from "../../shell/files";
import { parseLink } from "../../shell/links";
import { client, navigate, openSurface, setting, type ChatRef } from "../../shell/api";
import type { MenuEntry } from "../../ui";
import { assetAt, isPicture, isWebPage } from "./assets";
import type { ChatView } from "./view";
import { openWeb, safe } from "./web";

export const placeOf = (file: ChatFileLink | null) => ({ line: file?.line ?? undefined, endLine: file?.endLine ?? undefined, column: file?.column ?? undefined });

const commit = /^https:[^?#]*\/commit\/[0-9a-f]{7,40}\b/i;

/** A commit of the chat's own repository as its change, any other on the web. */
async function openCommit(view: ChatView, url: string) {
  const sha = view.chat && (await ChatPulls.commit(view.chat.server, view.chat.thread, url).catch(() => null));
  if (sha) openDiff(view.chat, { scope: { kind: "commit", sha } });
  else await openWeb(url);
}

/** `editor` opens a file in the preferred editor, as Ctrl does, and a picture of the web in the browser. */
export function openLink(view: ChatView, url: string, editor = false) {
  if (url.startsWith("#")) return;
  if (safe.test(url)) {
    const asset = assetAt(url, "");
    if (!editor && isWebPage.test(url) && (isPicture.test(url) || asset.media === "video")) view.gallery.set({ images: [asset], at: 0 });
    else if (!editor && commit.test(url)) void openCommit(view, url);
    else void openWeb(url);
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
