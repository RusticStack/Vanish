// The rows of the keybindings page: every command with its shortcuts, where they come from, and which clash.
import { APP_KEYBINDINGS, DEFAULT_KEYBINDINGS } from "../../../shell/api";
import type { KeyRule } from "../../../shell/api";
import { sameWhen } from "./when";

/** "app": fixed by the app; it is not in the server's file. */
type Source = "default" | "custom" | "project" | "app";

export interface KeyRow {
  id: string;
  command: string;
  label: string;
  /** Empty when the command has no shortcut. */
  keys: string;
  when: string;
  source: Source;
  /** The default it stands in place of. */
  original: KeyRule | null;
  /** The labels of commands with the same keys in the same situation. */
  clashes: readonly string[];
}

interface KeyGroup {
  title: string;
  rows: readonly KeyRow[];
}

const fixed = new Set(APP_KEYBINDINGS.map((rule) => rule.command));
const isApp = (command: string) => fixed.has(command);

const defaults: readonly KeyRule[] = DEFAULT_KEYBINDINGS.map((rule) => ({ ...rule, when: sameWhen(rule.when) }));

/** Commands without a shortcut of their own at first. */
const unbound = [
  "composer.cycleHost", "chat.citeSelection", "thread.previousTurn", "thread.nextTurn", "thread.recent.next", "thread.recent.previous",
  "thread.toggleRead", "thread.popout", "thread.regenerateTitle", "thread.moveAfterTurn", "thread.stopThenMove",
];
const known = new Set([...defaults.map((rule) => rule.command), ...unbound]);

const names: Record<string, string> = {
  "sidebar.find": "Find Projects and Chats",
  "usage.open": "Usage: Toggle",
  "view.reopenClosed": "Reopen Closed Tab",
  "preview.focusUrl": "Preview: Focus Address",
  "preview.find": "Preview: Find on Page",
  "usage.period.day": "Usage: Past 24 Hours",
  "usage.period.week": "Usage: 7 Days",
  "usage.period.month": "Usage: 30 Days",
  "usage.period.quarter": "Usage: 90 Days",
  "thread.toggleRead": "Thread: Toggle Read/Unread",
  "thread.moveAfterTurn": "Move after this turn",
  "thread.stopThenMove": "Stop, then move",
  "thread.popout": "Thread: Pop Out into Window",
  "git.homes": "Git remotes and large files",
  "thread.goToAgents": "Thread: Go to Running Subagents",
  "thread.releaseSession": "Thread: Release Session",
  "chat.newOnBranch": "Chat: New on This Branch",
};

const words = (text: string) =>
  text
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .split(/[-_\s]+/)
    .filter(Boolean)
    .map((word) => word[0]!.toUpperCase() + word.slice(1))
    .join(" ");

/** "commandPalette.toggle" is "Command Palette: Toggle". */
export function commandLabel(command: string): string {
  if (names[command]) return names[command];
  const script = /^script\.(.+)\.run$/.exec(command);
  return script ? `Run Script: ${words(script[1]!)}` : command.split(".").map(words).join(": ");
}

/** The same chord always reads the same: here `mod` is Control. */
function chord(keys: string): string {
  const known = chords.get(keys);
  if (known !== undefined) return known;
  const parts = keys.toLowerCase().split("+");
  const key = parts.pop()!;
  const held = new Set(parts.map((part) => (part === "mod" ? "ctrl" : part)));
  const read = [...["ctrl", "alt", "shift", "cmd"].filter((name) => held.has(name)), key].join("+");
  chords.set(keys, read);
  return read;
}
// Every rule is compared with every other one.
const chords = new Map<string, string>();

const always = (when: string) => when === "" || when === "true";
const together = (a: string, b: string) => a !== "false" && b !== "false" && (always(a) || always(b) || a === b);

/** What else runs on these keys in the same situation. */
export function clashes(rows: readonly KeyRow[], keys: string, when: string, except: string): string[] {
  if (keys === "") return [];
  const wanted = chord(keys);
  const at = sameWhen(when);
  const labels = rows.filter((row) => row.id !== except && row.keys !== "" && chord(row.keys) === wanted && together(row.when, at)).map((row) => row.label);
  return [...new Set(labels)].sort();
}

const same = (a: KeyRule, b: KeyRule) => a.command === b.command && chord(a.keys) === chord(b.keys);
const equal = (a: KeyRule, b: KeyRule) => same(a, b) && (a.when ?? "") === (b.when ?? "");

/** The default a changed rule most likely replaced: one of its command that is not there any more. */
function originalOf(rule: KeyRule, rules: readonly KeyRule[]): KeyRule | null {
  const own = defaults.filter((entry) => entry.command === rule.command);
  const free = own.filter((entry) => !rules.some((other) => same(other, entry) && (other.when === entry.when || other.when === "false")));
  return (
    own.find((entry) => equal(entry, rule)) ??
    (rule.when === "false" ? own.find((entry) => same(entry, rule)) : undefined) ??
    free.find((entry) => entry.when === rule.when) ??
    free[0] ??
    own.find((entry) => entry.when === rule.when) ??
    own[0] ??
    null
  );
}

/** Unassigned: the default is kept in the file with a condition that never holds. */
export const isUnassigned = (row: KeyRow) => row.keys === "" || (row.when === "false" && row.original !== null && chord(row.original.keys) === chord(row.keys));

const usageOrder = ["usage.open", "usage.cost", "usage.tokens", "usage.limits", "usage.period.day", "usage.period.week", "usage.period.month", "usage.period.quarter"];
const order = (command: string) => {
  const usage = usageOrder.indexOf(command);
  // Jump 2 comes before jump 10, and usage in the order of its page.
  return usage >= 0 ? `usage.${usage}` : command.replace(/\d+$/, (digits) => digits.padStart(3, "0"));
};

/** `rules` is the server's list, later rules first in line; null while no server told its own. */
export function keyRows(rules: readonly KeyRule[] | null): KeyRow[] {
  const all = (rules ? [...defaults.filter((rule) => isApp(rule.command)), ...rules] : defaults).map((rule) => ({ ...rule, when: sameWhen(rule.when) })).filter((rule) => known.has(rule.command) || rule.command.startsWith("script."));
  const rows = new Map<string, KeyRow>();
  for (const rule of all) {
    const original = originalOf(rule, all);
    const source: Source = isApp(rule.command) ? "app" : rule.command.startsWith("script.") ? "project" : original && equal(original, rule) ? "default" : "custom";
    const id = `${rule.command} ${rule.keys} ${rule.when}`;
    rows.set(id, { id, command: rule.command, label: commandLabel(rule.command), keys: rule.keys, when: rule.when, source, original, clashes: [] });
  }
  const bound = new Set(all.map((rule) => rule.command));
  for (const command of known) {
    if (!bound.has(command)) rows.set(command, { id: command, command, label: commandLabel(command), keys: "", when: "", source: "default", original: null, clashes: [] });
  }
  const list = [...rows.values()];
  for (const row of list) if (!isUnassigned(row)) row.clashes = clashes(list, row.keys, row.when, row.id);
  const key = new Map(list.map((row) => [row, `${order(row.command)} ${row.keys}`]));
  return list.sort((a, b) => (key.get(a)! < key.get(b)! ? -1 : 1));
}

const groups: readonly { title: string; prefixes: readonly string[] }[] = [
  { title: "Navigation", prefixes: ["navigation", "sidebar", "rightPanel", "commandPalette", "filePicker", "projectSearch", "editor", "settings", "workspace", "view", "threadPanel", "zoom"] },
  { title: "Threads", prefixes: ["thread", "chat", "pullRequest"] },
  { title: "Composer", prefixes: ["composer", "modelPicker"] },
  { title: "Terminal", prefixes: ["terminal"] },
  { title: "Preview & diff", prefixes: ["preview", "diff"] },
  { title: "Usage", prefixes: ["usage"] },
  { title: "Project scripts", prefixes: ["script"] },
];

export function keyGroups(rows: readonly KeyRow[]): KeyGroup[] {
  return groups
    .map(({ title, prefixes }) => ({ title, rows: rows.filter((row) => prefixes.includes(row.command.split(".")[0]!)) }))
    .filter((group) => group.rows.length > 0);
}

/** Every word of the query is in the label, the id, the keys or the condition. */
export function matching(rows: readonly KeyRow[], query: string, keyText: (keys: string) => string): readonly KeyRow[] {
  const wanted = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (wanted.length === 0) return rows;
  return rows.filter((row) => {
    const text = `${row.label} ${row.command} ${row.keys} ${row.keys ? keyText(row.keys) : "unassigned"} ${row.when} ${row.source}`.toLowerCase();
    return wanted.every((word) => text.includes(word));
  });
}

/** Commands that can be given a shortcut, by their label. */
export const assignable = (rows: readonly KeyRow[]) =>
  [...new Map(rows.filter((row) => row.source !== "app").map((row) => [row.command, row.label]))].map(([command, label]) => ({ command, label })).sort((a, b) => (a.label < b.label ? -1 : 1));
