import type { GhosttyHost } from "@t3tools/terminal-ghostty/host";
import { type M, mSource, msg } from "gt-react";

import { isMonospaceFamily } from "../../appearanceFonts";
import { SELECTION_MULTI_CLICK_INTERVAL_MS } from "../../lib/selectionActions";
import { observeResize } from "../../lib/observeResize";
import { isPressMove } from "../../lib/pressPointer";

type TerminalLabels = ReturnType<GhosttyHost["labels"]>;

const terminalLabels = (resolve: M): TerminalLabels => ({
  input: resolve(msg("Terminal input")),
  scrollback: resolve(msg("Terminal scrollback")),
});

/** The web app's labels, resize batching and font probe, for every surface it creates. */
export const webGhosttyHost: GhosttyHost = {
  observeResize: (element, callback) => observeResize(element, () => callback()),
  isMonospaceFamily,
  labels: () => terminalLabels(mSource),
  selectionMultiClickIntervalMs: SELECTION_MULTI_CLICK_INTERVAL_MS,
  primaryPasteEnabled: () => window.desktopBridge?.getPrimaryPasteEnabled?.() !== false,
  isPressMove,
};
