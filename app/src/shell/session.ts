// The run of the app: written to the local log, and said once if the last one broke off.
import { appInfo, cleanup, effect, lifecycle, network, wakeCount } from "nsh";
import { Application } from "nsh/desktop";
import { Diagnostics, Live } from "vanish-native";
import { onPhone, toast } from "../ui";
import { flushDrafts } from "./drafts";

let quitReason = "the last window closed";

/** For the log. */
export const noteQuitReason = (reason: string) => {
  quitReason = reason;
};

// Listened to outside every component: a window that closes takes its own listeners
// with it before the app quits.
Application.on("quit", async () => {
  await flushDrafts();
  Live.stop();
  Diagnostics.ended(quitReason);
});

/** Call once as the shell starts. */
export function useSession() {
  // How long a start took can be read off the log: the first of these frames is on screen by the second.
  requestAnimationFrame(() => requestAnimationFrame(() => Diagnostics.note("first picture")));
  cleanup(Live.onBusy((title) => toast({ id: "client-busy", type: "warning", title })));
  effect(() => Live.setVisible(lifecycle() !== "background"));
  effect(() => Live.setFocused(lifecycle() === "active"));
  effect(() => Live.setOnline(network().online));
  effect(() => {
    if (wakeCount() > 0) Live.woke();
  });
  // Android ends an app without a word, and may do so whenever it is not on screen.
  effect(() => {
    if (onPhone() && lifecycle() !== "active") void flushDrafts();
  });
  if (Diagnostics.start(appInfo().version ?? "unknown").uncleanEnd && !onPhone()) {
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
