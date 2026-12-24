// Every action with a name. The command palette, the menus and the shortcuts read it.
import { untracked } from "nsh";
import type { IconName } from "../ui";
import { scopedRegistry } from "./scoped";

export interface Command {
  /** The id shortcuts use, such as `chat.new`. */
  id: string;
  /** What the palette and menus say. A command without a title is for shortcuts only. */
  title?: string;
  icon?: IconName;
  keywords?: string[];
  /** Reactive: false keeps it out of the palette and lets its key pass. */
  enabled?: () => boolean;
  run: () => void;
}

const registry = scopedRegistry<Command>();

/**
 * Adds commands until the returned function is called or the component that added
 * them goes away. Of two with one id, the newer of the window in front runs.
 */
export function registerCommands(commands: readonly Command[], live?: () => boolean) {
  return registry.add(commands.map((command) => [command.id, command] as const), live);
}

/** The command an id runs now, if there is one and it is enabled. Reactive. */
export function command(id: string): Command | undefined {
  const found = registry.pick(id);
  return found && (found.enabled?.() ?? true) ? found : undefined;
}

/** The enabled commands that have a title. Reactive. */
export function listedCommands(): Command[] {
  return registry
    .names()
    .map(command)
    .filter((found): found is Command => !!found?.title);
}

/** Runs a command; false when it is not there or not enabled. */
export function runCommand(id: string): boolean {
  const found = untracked(() => command(id));
  if (!found) return false;
  found.run();
  return true;
}
