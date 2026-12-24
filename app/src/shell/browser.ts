// Where a web link opens: in the user's own browser or in the app's. Not part of `api`: the browser
// itself uses `api`, and they would import each other.
import { openUrl } from "nsh";
import { focusedWindow } from "nsh/desktop";
import { openInBrowser } from "../features/preview";
import { toast } from "../ui";
import { controlHeld } from "./keys/held";
import { setting } from "./settings";

export { openInBrowser };

const web = /^https?:/i;

/** `outside`: in the user's own browser whatever the setting says, as with Ctrl held. */
export async function openWebLink(url: string, outside = controlHeld()) {
  // Another window than the main one has no panel.
  const main = (focusedWindow()?.id ?? "main") === "main";
  if (!outside && main && web.test(url) && setting("browserLinkTarget") === "app" && openInBrowser(url)) return;
  const { opened } = await openUrl(url).catch(() => ({ opened: false }));
  if (!opened) toast({ type: "error", title: "Unable to open link in browser", description: url });
}
