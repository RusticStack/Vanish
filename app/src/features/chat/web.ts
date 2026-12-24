// Pages of the web.
import { openUrl } from "nsh";
import { toast } from "../../ui";

export const safe = /^(https?|mailto|irc|ircs|xmpp):/i;

export async function openWeb(url: string) {
  if (!safe.test(url)) return;
  const opened = (await openUrl(url).catch(() => ({ opened: false }))).opened;
  if (!opened) toast({ type: "error", title: "Unable to open link in browser", description: url });
}
