// The run of the app: written to the local log, and said once if the last one broke off.
import { appInfo } from "nsh";
import { Application } from "nsh/desktop";
import { Diagnostics, Live } from "vanish-native";
import { toast } from "../ui";
import { flushDrafts } from "./drafts";

let quitReason = "the last window closed";

// Listened to outside every component: a window that closes takes its own listeners
// with it before the app quits.
Application.on("quitRequest", () => {
  quitReason = "quit asked for by the user or the system";
  // While something listens, the app decides: there is nothing to wait for.
  Application.quit();
});
Application.on("quit", async () => {
  await flushDrafts();
  Live.stop();
  Diagnostics.ended(quitReason);
});

/** Call once as the shell starts. */
export function useSession() {
  if (Diagnostics.start(appInfo().version ?? "unknown").uncleanEnd) {
    toast({
      id: "unclean-end",
      type: "warning",
      title: "Vanish did not close normally last time",
      description: "Your drafts are kept.",
      timeout: 0,
      actions: [{ label: "Open log", onPress: () => Diagnostics.openLog() }],
    });
  }
}
