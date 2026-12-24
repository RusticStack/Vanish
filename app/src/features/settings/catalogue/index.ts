// Every setting of every page, in the order the pages show them.
import { appearance } from "./appearance";
import { browser } from "./browser";
import { chat, diffs, general } from "./device";
import { devices } from "./devices";
import { labs, maintenance, sourceControl, threads, worktrees } from "./server";
import type { Entry, PageCatalogue } from "./types";

export const catalogue: readonly PageCatalogue[] = [general, appearance, chat, diffs, threads, browser, devices, sourceControl, worktrees, maintenance, labs];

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
