// Pages of the web.
import { openWebLink } from "../../shell/browser";

export const safe = /^(https?|mailto|irc|ircs|xmpp):/i;

export async function openWeb(url: string) {
  if (safe.test(url)) await openWebLink(url);
}
