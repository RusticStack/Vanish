// Which side panel and terminal drawer are open for each chat. Kept while the app runs.
import { computed, signal, untracked } from "nsh";
import { chatKey, type ChatRef } from "./client";
import { route } from "./navigation";
import type { IconName } from "../ui";

export const surfaceKinds = {
  preview: { title: "Browser", icon: "globe", key: "b" },
  terminal: { title: "Terminal", icon: "square-terminal", key: "t" },
  files: { title: "Files", icon: "files", key: "f" },
  diff: { title: "Diff", icon: "file-diff", key: "d" },
  device: { title: "Device", icon: "smartphone", key: "m" },
  subagents: { title: "Subagents", icon: "bot", key: "a" },
  thread: { title: "Side chat", icon: "messages-square", key: "s" },
  file: { title: "File", icon: "file-text", key: null },
  "workflow-run": { title: "Workflow run", icon: "workflow", key: null },
} satisfies Record<string, { title: string; icon: IconName; key: string | null }>;

export type SurfaceKind = keyof typeof surfaceKinds;

export interface Surface {
  id: string;
  kind: SurfaceKind;
  title: string;
  /** A file path, a terminal id: what tells two surfaces of a kind apart. */
  resource?: string;
  /** The other chat a side chat shows. */
  chat?: ChatRef;
}

export interface PanelState {
  open: boolean;
  maximized: boolean;
  terminal: boolean;
  surfaces: readonly Surface[];
  active: string | null;
}

const closed: PanelState = { open: false, maximized: false, terminal: false, surfaces: [], active: null };
// The chats visited last keep their panels.
const LIMIT = 100;
const states = signal<ReadonlyMap<string, PanelState>>(new Map());
const reopen: { key: string; surface: Surface }[] = [];
const version = signal(0);

/** The chat (or draft) whose panels are on screen, null on pages without panels. */
export const panelKey = computed(() => {
  const at = route();
  if (at.name === "chat") return chatKey(at.chat);
  if (at.name === "draft") return `draft/${at.server}/${at.projectId ?? ""}`;
  return at.name === "home" ? "home" : null;
});

export const panel = computed(() => {
  const key = panelKey();
  return (key !== null && states().get(key)) || closed;
});

function update(key: string | null, change: (state: PanelState) => PanelState) {
  if (key === null) return;
  const next = new Map(untracked(states));
  const state = change(next.get(key) ?? closed);
  next.delete(key);
  next.set(key, state);
  if (next.size > LIMIT) next.delete(next.keys().next().value!);
  states.set(next);
}

const here = (change: (state: PanelState) => PanelState) => update(untracked(panelKey), change);

export function openSurface(kind: SurfaceKind, options: { resource?: string; title?: string; chat?: ChatRef } = {}) {
  const resource = options.chat ? chatKey(options.chat) : options.resource;
  const id = resource ? `${kind}:${resource}` : kind;
  const surface: Surface = { id, kind, title: options.title ?? surfaceKinds[kind].title, resource: options.resource, chat: options.chat };
  here((state) => ({
    ...state,
    open: true,
    active: id,
    surfaces: state.surfaces.some((item) => item.id === id) ? state.surfaces : [...state.surfaces, surface],
  }));
}

export function activateSurface(id: string) {
  here((state) => ({ ...state, active: id }));
}

export function closeSurface(id: string) {
  const key = untracked(panelKey);
  here((state) => {
    const at = state.surfaces.findIndex((item) => item.id === id);
    if (at < 0) return state;
    reopen.push({ key: key!, surface: state.surfaces[at]! });
    if (reopen.length > 10) reopen.shift();
    version.set(untracked(version) + 1);
    const surfaces = state.surfaces.filter((item) => item.id !== id);
    const active = state.active === id ? (surfaces[Math.min(at, surfaces.length - 1)]?.id ?? null) : state.active;
    return { ...state, surfaces, active };
  });
}

export const canReopen = () => {
  version();
  return reopen.some((entry) => entry.key === panelKey());
};

export function reopenSurface() {
  const key = untracked(panelKey);
  for (let at = reopen.length - 1; at >= 0; at--) {
    if (reopen[at]!.key !== key) continue;
    const [entry] = reopen.splice(at, 1);
    version.set(untracked(version) + 1);
    openSurface(entry!.surface.kind, entry!.surface);
    return;
  }
}

/** Shows the empty panel's list, or the surface that was open. */
export const setPanelOpen = (open: boolean) => here((state) => ({ ...state, open, maximized: open && state.maximized }));
export const togglePanel = () => setPanelOpen(!untracked(panel).open);
export const toggleMaximized = () => here((state) => ({ ...state, open: true, maximized: !state.maximized }));
/** Back to the list of surfaces without closing any. */
export const showSurfaceList = () => here((state) => ({ ...state, open: true, active: null }));

export const setTerminalOpen = (open: boolean) => here((state) => ({ ...state, terminal: open }));
export const toggleTerminal = () => setTerminalOpen(!untracked(panel).terminal);
