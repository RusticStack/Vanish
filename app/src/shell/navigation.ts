import { computed, signal, untracked } from "nsh";
import { onPhone } from "../ui/form";
import { sameChat, type ChatRef } from "./client";

export const settingsPages = [
  "general", "appearance", "chat", "diffs", "keybindings", "snapshots",
  // Only a phone's: what the closed app tells.
  "notifications",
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
/** What only one of the two forms of the app has. */
const deskOnly: readonly SettingsPage[] = ["keybindings", "orca"];
const phoneOnly: readonly SettingsPage[] = ["notifications"];
export const hasSettingsPage = (page: SettingsPage) => !toCome.includes(page) && !(onPhone() ? deskOnly : phoneOnly).includes(page);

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

/** On a phone a page lies on the one it was opened from: the list of chats at the bottom, a chat
 *  on it, and what was opened from there. A page that lies there already comes up again. */
function stacked(entries: readonly Route[], to: Route): readonly Route[] {
  const at = entries.findIndex((entry) => sameRoute(entry, to));
  if (at >= 0) return entries.slice(0, at + 1);
  return [...entries.filter((entry) => entry.name !== "draft"), to];
}

const show = (entries: readonly Route[]) => state.set({ entries, index: entries.length - 1 });

/** What lies under the page on screen, that page last. For the phone's stack. */
export const pages = computed(() => state().entries);

/** Opens a page right on the list, whatever was open: from a notification or a link. */
export function openFresh(to: Route) {
  const [list] = untracked(state).entries;
  if (onPhone()) show(stacked([list!], to));
  else navigate(to);
}

export function navigate(to: Route) {
  const { entries, index } = untracked(state);
  if (sameRoute(entries[index]!, to)) return;
  if (onPhone()) return show(stacked(entries, to));
  const next = [...entries.slice(0, index + 1), to].slice(-LIMIT);
  state.set({ entries: next, index: next.length - 1 });
}

/** Puts `to` in place of the current entry: after deleting what it showed. */
export function replace(to: Route) {
  const { entries, index } = untracked(state);
  if (onPhone()) return show(stacked(entries.slice(0, Math.max(1, index)), to));
  state.set({ entries: entries.map((entry, i) => (i === index ? to : entry)), index });
}

export function goBack() {
  const { entries, index } = untracked(state);
  if (index === 0) return;
  if (onPhone()) show(entries.slice(0, index));
  else state.set({ entries, index: index - 1 });
}

export function goForward() {
  const { entries, index } = untracked(state);
  if (index < entries.length - 1) state.set({ entries, index: index + 1 });
}

/** From a utility page or settings, back to the chat or draft that was last on screen. */
export function leaveUtility() {
  if (onPhone()) return goBack();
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
