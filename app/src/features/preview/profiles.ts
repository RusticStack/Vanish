// The servers know the profiles of this app, since agents can name them.
import { effect, untracked } from "nsh";
import { Browser } from "vanish-native";
import { client, firstBrowserProfile, setting } from "../../shell/api";

/** Tells each server once it is connected, and all of them after a change. */
export function reportProfiles() {
  const told = new Map<string, string>();
  effect(() => {
    const own = [...setting("browserProfiles")];
    const first = firstBrowserProfile();
    const rate = setting("browserRecordingFrameRate");
    const report = JSON.stringify([own, first, rate]);
    const connected = client().connections().filter((connection) => connection.connected).map((connection) => connection.server);
    // A server that comes back may have started anew and knows none.
    for (const server of [...told.keys()]) if (!connected.includes(server)) told.delete(server);
    for (const server of connected) {
      if (told.get(server) === report) continue;
      told.set(server, report);
      untracked(() => Browser.reportProfiles(server, own, first, rate)).catch((error) => {
        console.warn("the browser's profiles could not be told", error);
        if (told.get(server) === report) told.delete(server);
      });
    }
  });
}
