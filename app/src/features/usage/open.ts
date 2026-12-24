// Pages of the vendors open in the browser.
import { openUrl } from "nsh";
import { toast } from "../../ui";

export async function openPage(url: string) {
  const { opened } = await openUrl(url).catch(() => ({ opened: false }));
  if (!opened) toast({ type: "error", title: "Unable to open link in browser", description: url });
}
