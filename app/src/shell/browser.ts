// Where a web link opens: in the user's own browser or in the app's. Not part of `api`: the browser
// itself uses `api`, and they would import each other.
import { openUrl, untracked } from "nsh";
import { Browser } from "vanish-native";
import { browserServer, openInBrowser } from "../features/preview";
import { toast } from "../ui";
import { controlHeld } from "./keys/held";
import { setting } from "./settings";

export { openInBrowser };

const web = /^https?:/i;

/**
 * Opens a web link of the chat in front, or of a page about `server`. `outside`: in the user's own
 * browser whatever the setting says, as with Ctrl held. A link to the server's own computer, such as
 * its dev server at localhost, has only one place when that is another computer: the browser there.
 */
export async function openWebLink(url: string, outside = controlHeld(), server = untracked(browserServer)) {
  if (server !== null && web.test(url) && Browser.isOnlyThere(server, url)) {
    if (untracked(browserServer) === server) openInBrowser(url);
    else toast({ type: "error", title: "This address is on another computer", description: `Open ${url} from a chat on that computer.` });
    return;
  }
  if (!outside && web.test(url) && setting("browserLinkTarget") === "app" && openInBrowser(url)) return;
  const { opened } = await openUrl(url).catch(() => ({ opened: false }));
  if (!opened) toast({ type: "error", title: "Unable to open link in browser", description: url });
}

/**
 * Shows a file of the chat's server in the browser there. `address` is where the app reads it, which
 * may be the end of a tunnel: the server's browser finds it by the path alone. False when the browser
 * at hand is on another server.
 */
export const openServerFile = (address: string, server = untracked(browserServer)) =>
  server === untracked(browserServer) && openInBrowser(address.replace(/^https?:\/\/[^/]+(?=\/api\/assets\/)/i, ""));
