// What the keybindings page searches for. The search over all settings can start it.
import { signal } from "nsh";
import { APP_KEYBINDINGS, DEFAULT_KEYBINDINGS } from "../../../shell/api";
import { commandLabel } from "./rows";

export const keybindingSearch = signal("");

const labels = [...new Set([...DEFAULT_KEYBINDINGS, ...APP_KEYBINDINGS].map((rule) => commandLabel(rule.command).toLowerCase()))];

/** Whether a command with a shortcut has all these words in its name. */
export const namesCommand = (words: readonly string[]) => labels.some((label) => words.every((word) => label.includes(word)));
