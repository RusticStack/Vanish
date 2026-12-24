// Pages of the web.
import { openInBrowser, openWebLink } from "../../shell/browser";
import type { MenuEntry } from "../../ui";
import type { ChatView } from "./view";

export const safe = /^(https?|mailto|irc|ircs|xmpp):/i;
const page = /^https?:/i;

/** `place` leaves the choice to the setting, unless it names one. */
export async function openWeb({ chat }: ChatView, url: string, place?: "here" | "outside") {
  if (!safe.test(url)) return;
  if (place === "here" && page.test(url) && openInBrowser(url)) return;
  await openWebLink(url, place ? true : undefined, chat?.server);
}

/** Both places a page can open in. */
export const webMenu = (view: ChatView, url: string): MenuEntry[] => [
  { label: "Open in Vanish", icon: "globe", onSelect: () => void openWeb(view, url, "here") },
  { label: "Open in your browser", icon: "external-link", onSelect: () => void openWeb(view, url, "outside") },
];
