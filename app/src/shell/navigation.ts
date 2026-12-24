import { computed, signal, untracked } from "nsh";
import { sameChat, type ChatRef } from "./client";

export const settingsPages = [
  "general", "appearance", "chat", "diffs", "keybindings", "snapshots",
  "providers", "tools", "threads", "browser", "devices", "scheduled",
  "projects", "source-control", "worktrees",
  "connections", "orca", "secrets",
  "maintenance", "labs", "about", "archive",
  // Reached from Maintenance and About, not from the list.
  "diagnostics", "licenses",
] as const;
export type SettingsPage = (typeof settingsPages)[number];

/** Pages that come with a feature still to be built. Take a page out here and it is back everywhere. */
const toCome: readonly SettingsPage[] = ["snapshots", "browser", "devices"];
export const hasSettingsPage = (page: SettingsPage) => !toCome.includes(page);

export type Route =
  | { name: "home" }
  | { name: "chat"; chat: ChatRef }
  /** A chat not yet started; `projectId` null is one without a project. */
  | { name: "draft"; server: string; projectId: string | null }
  | { name: "workflows" }
  | { name: "usage" }
  | { name: "settings"; page: SettingsPage }
  | { name: "gallery" };

const LIMIT = 100;
const state = signal<{ entries: readonly Route[]; index: number }>({ entries: [{ name: "home" }], index: 0 });

export const route = computed(() => state().entries[state().index]!);
export const canGoBack = computed(() => state().index > 0);
export const canGoForward = computed(() => state().index < state().entries.length - 1);

export function sameRoute(a: Route, b: Route) {
  if (a.name !== b.name) return false;
  if (a.name === "chat") return sameChat(a.chat, (b as typeof a).chat);
  if (a.name === "draft") return a.server === (b as typeof a).server && a.projectId === (b as typeof a).projectId;
  if (a.name === "settings") return a.page === (b as typeof a).page;
  return true;
}

export function navigate(to: Route) {
  const { entries, index } = untracked(state);
  if (sameRoute(entries[index]!, to)) return;
  const next = [...entries.slice(0, index + 1), to].slice(-LIMIT);
  state.set({ entries: next, index: next.length - 1 });
}

/** Puts `to` in place of the current entry: after deleting what it showed. */
export function replace(to: Route) {
  const { entries, index } = untracked(state);
  state.set({ entries: entries.map((entry, i) => (i === index ? to : entry)), index });
}

export function goBack() {
  const { entries, index } = untracked(state);
  if (index > 0) state.set({ entries, index: index - 1 });
}

export function goForward() {
  const { entries, index } = untracked(state);
  if (index < entries.length - 1) state.set({ entries, index: index + 1 });
}

/** From a utility page or settings, back to the chat or draft that was last on screen. */
export function leaveUtility() {
  const { entries, index } = untracked(state);
  for (let at = index - 1; at >= 0; at--) {
    const entry = entries[at]!;
    if (entry.name === "chat" || entry.name === "draft" || entry.name === "home") return navigate(entry);
  }
  navigate({ name: "home" });
}

/** The chat on screen, if the main area shows one. */
export const currentChat = computed(() => {
  const at = route();
  return at.name === "chat" ? at.chat : null;
});
