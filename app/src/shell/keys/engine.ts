// Binds, for the situation on screen, the keystrokes that would run something now.
import { cleanup, computed, effect, keymap, untracked } from "nsh";
import { dialogOpen } from "../../ui";
import { client, type KeyRule } from "../client";
import { command, runCommand } from "../commands";
import { popoutInFront } from "../front";
import { used } from "../in-use";
import { focusMain } from "../notify";
import { keyContext } from "./context";
import { DEFAULT_KEYBINDINGS } from "./defaults";
import { parseWhen, type When } from "./when";

interface Compiled {
  keys: string;
  command: string;
  when: When | null;
}

// Where Ctrl+Enter sends a message, what it does otherwise moves to Shift.
const SHIFTED = new Set(["composer.sendAlternate", "composer.sendBackground", "composer.sendAndNextThread"]);

let compiled: { source: readonly KeyRule[]; shift: boolean; rules: Compiled[] } | null = null;

/** The rules in force, later ones winning. Reactive. */
function rules(): Compiled[] {
  const source: readonly KeyRule[] = client().keybindings() ?? DEFAULT_KEYBINDINGS;
  const shift = keyContext("composerRequiresModifier");
  if (compiled?.source !== source || compiled.shift !== shift) {
    compiled = {
      source,
      shift,
      rules: source.map((rule) => ({
        keys: shift && rule.keys === "mod+enter" && SHIFTED.has(rule.command) ? "mod+shift+enter" : rule.keys,
        command: rule.command,
        when: rule.when === undefined ? () => true : parseWhen(rule.when),
      })),
    };
  }
  return compiled.rules;
}

// A focused terminal owns the Control chords, such as the prefix of tmux, whatever the user's file says.
// Escape belongs to an open dialog, which gets its keys after these.
const inTheWay = (rule: Compiled) => (rule.command === "sidebar.toggle" && keyContext("terminalFocus")) || (rule.keys === "escape" && dialogOpen());
const applies = (rule: Compiled) => (rule.when?.(keyContext) ?? false) && !inTheWay(rule);

/** Which command each keystroke runs right now. */
function activeBindings(): Map<string, string> {
  const bound = new Map<string, string>();
  const list = rules();
  for (let index = list.length - 1; index >= 0; index--) {
    const rule = list[index]!;
    if (!bound.has(rule.keys) && applies(rule) && command(rule.command)) bound.set(rule.keys, rule.command);
  }
  return bound;
}

/** The keystroke a menu or tooltip shows for a command: the newest rule of it. Reactive. */
export function shortcutFor(id: string): string | undefined {
  const list = rules();
  for (let index = list.length - 1; index >= 0; index--) {
    if (list[index]!.command === id) return list[index]!.keys;
  }
  return undefined;
}

/** The command of a keystroke, on whatever screen it holds. Reactive. */
export const commandOn = (keys: string) => rules().findLast((rule) => rule.keys === keys)?.command;

// What a popped-out chat has no place for: its keys bring the main window forward.
const IN_MAIN = new Set(["commandPalette.toggle", "filePicker.toggle", "projectSearch.toggle", "sidebar.find", "chat.new", "chat.newLocal", "chat.newWithoutProject", "usage.open"]);

function press(id: string) {
  used();
  const away = IN_MAIN.has(id) && untracked(popoutInFront) !== null;
  if (runCommand(id) && away) focusMain();
}

/** Runs the shortcut engine while the caller lives. */
export function useShortcuts() {
  const table = computed(() => [...activeBindings()].map(([keys, id]) => `${keys} ${id}`).join("\n"));
  // The message field is an editor with keys of its own (Control and Enter, Alt and the arrows).
  const inComposer = computed(() => keyContext("composerFocus"));
  const overFocused = computed(() => keyContext("terminalFocus") || inComposer());
  effect(() => {
    const over = overFocused();
    const when = inComposer() ? ("always" as const) : undefined;
    const options = { overFocused: over, when, scope: "app" as const };
    const entries: [string, string][] = [];
    for (const line of table().split("\n")) {
      if (!line) continue;
      entries.push(line.split(" ") as [string, string]);
    }
    if (entries.length === 0) return;
    const batch: Record<string, () => void> = {};
    for (const [keys, id] of entries) batch[keys] = () => press(id);
    try {
      cleanup(keymap.bind(batch, options));
    } catch {
      const unbind: (() => void)[] = [];
      for (const [keys, id] of entries) {
        try {
          unbind.push(keymap.bind(keys, () => press(id), options));
        } catch (error) {
          // A user's rule may name a key the platform keeps or does not know.
          console.warn(`shortcut "${keys}" for ${id} is not usable`, error);
        }
      }
      cleanup(() => {
        for (const remove of unbind) remove();
      });
    }
  });
}
