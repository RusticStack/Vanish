// Every setting of every page, in the order the pages show them.
import { appearance } from "./appearance";
import { browser } from "./browser";
import { chat, diffs, general } from "./device";
import { devices } from "./devices";
import { labs, maintenance, sourceControl, threads, worktrees } from "./server";
import { snapshots } from "./snapshots";
import { onPhone } from "../../../ui";
import type { Entry, PageCatalogue } from "./types";

/** What only a window with a side panel, a keyboard and the fonts of a computer has. */
const deskOnly = new Set([
  "thread-notifications", "notifications-only-when-needed", "in-app-notifications", "agents-on-quit", "quit-shortcut",
  "navigation-entries", "send-shortcut", "side-thread-open-target", "file-link-open-target", "screen-reader-window-title", "diff-layout", "proactive-panels", "proactive-subagents",
  "shared-panel-width", "chat-width", "interface-font", "prompt-font", "code-font", "terminal-font", "separate-fonts", "thread-popout-windows",
  "snap-shot-enabled", "snap-shot-shortcut",
]);

/** What only a finger does. */
const phoneOnly = new Set(["swipe-left", "swipe-right"]);

const without = (ids: ReadonlySet<string>, pages: readonly PageCatalogue[]): readonly PageCatalogue[] =>
  pages.map((page) => ({
    ...page,
    sections: page.sections.map((section) => ({ ...section, entries: section.entries.filter((entry) => !ids.has(entry.id)) })).filter((section) => section.entries.length > 0),
  }));

const all: readonly PageCatalogue[] = [general, appearance, chat, diffs, snapshots, threads, browser, devices, sourceControl, worktrees, maintenance, labs];
export const catalogue = without(onPhone() ? deskOnly : phoneOnly, all);

/** The entry with this id. A wrong id is a mistake in the code. */
export function entryOf(id: string): Entry {
  for (const { sections } of catalogue) {
    for (const { entries } of sections) {
      const entry = entries.find((item) => item.id === id);
      if (entry) return entry;
    }
  }
  throw new Error(`no setting is called ${id}`);
}
