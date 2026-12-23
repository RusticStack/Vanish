// Menu lines made from commands, so a menu says and does what the shortcut does.
import type { MenuEntry } from "../ui";
import { command, runCommand } from "./commands";
import { shortcutFor } from "./keys/engine";

export function commandEntry(id: string, label?: string): MenuEntry {
  const found = command(id);
  if (!found) return null;
  return { label: label ?? found.title ?? id, icon: found.icon, keys: shortcutFor(id), onSelect: () => void runCommand(id) };
}
