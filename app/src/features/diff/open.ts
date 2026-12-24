// How the rest of the app opens the diff panel.
import { openSurface, type ChatRef } from "../../shell/api";
import { choose, defaultScope, wantFile, type DiffScope } from "./state";

export type { DiffScope } from "./state";

export interface OpenDiffOptions {
  /** Left out: what this chat showed last, else the default of this device. */
  scope?: DiffScope;
  /** The file to unfold and scroll to. */
  path?: string;
}

/** Opens the panel as a new one: with the default scope of this device. */
export const openNewDiff = (chat: ChatRef | null) => openDiff(chat, { scope: defaultScope() });

export function openDiff(chat: ChatRef | null, options: OpenDiffOptions = {}) {
  if (options.scope) choose(chat, { scope: options.scope, base: null, repository: null });
  if (options.path) wantFile(chat, options.path);
  openSurface("diff");
}
