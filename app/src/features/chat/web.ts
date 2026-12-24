// Pages of the web.
import { openInBrowser, openWebLink } from "../../shell/browser";
import type { MenuEntry } from "../../ui";

export const safe = /^(https?|mailto|irc|ircs|xmpp):/i;
const page = /^https?:/i;

/** `place` leaves the choice to the setting, unless it names one. */
export async function openWeb(url: string, place?: "here" | "outside") {
  if (!safe.test(url)) return;
  if (place === "here" && page.test(url) && openInBrowser(url)) return;
  await (place ? openWebLink(url, true) : openWebLink(url));
}

/** Both places a page can open in. */
export const webMenu = (url: string): MenuEntry[] => [
  { label: "Open in Vanish", icon: "globe", onSelect: () => void openWeb(url, "here") },
  { label: "Open in your browser", icon: "external-link", onSelect: () => void openWeb(url, "outside") },
];
