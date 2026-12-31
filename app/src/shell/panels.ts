// Which side panel and terminal drawer are open for each chat. The tabs of the chats visited last come back
// with the app.
import { batch, cleanup, computed, context, signal, Storage, untracked, type JSX } from "nsh";
import { ChatAlone, Live } from "vanish-native";
import { chatKey, firstProject, type ChatRef } from "./client";
import { chatInFront, hasWindow, popoutInFront } from "./front";
import { currentChat, route } from "./navigation";
import { newChat } from "./new-chat";
import { setSetting, setting } from "./settings";
import type { IconName } from "../ui";
import { onePage } from "../ui/form";

export const surfaceKinds = {
  preview: { title: "Browser", icon: "globe", key: "b" },
  terminal: { title: "Terminal", icon: "square-terminal", key: "t" },
  files: { title: "Files", icon: "files", key: "f" },
  diff: { title: "Diff", icon: "file-diff", key: "d" },
  device: { title: "Device", icon: "smartphone", key: "m" },
  subagents: { title: "Subagents", icon: "bot", key: "a" },
  thread: { title: "Side chat", icon: "messages-square", key: "s" },
  file: { title: "File", icon: "file-text", key: null },
  /** A file or a long text that came with a message. */
  attachment: { title: "Attachment", icon: "file-text", key: null },
  "workflow-run": { title: "Workflow run", icon: "workflow", key: null },
} satisfies Record<string, { title: string; icon: IconName; key: string | null }>;

export type SurfaceKind = keyof typeof surfaceKinds;

export interface Surface {
  id: string;
  kind: SurfaceKind;
  title: string;
  /** A file path, a terminal id, the id of an attachment: what tells two surfaces of a kind apart. */
  resource?: string;
  /** The other chat a side chat shows. */
  chat?: ChatRef;
  /** A tab in italics: the next one of its kind takes its place. */
  preview?: boolean;
  /** Where in a file to look. Each request counts, also one for the same line. */
  place?: { line?: number; endLine?: number; column?: number; request: number };
}

interface PanelState {
  open: boolean;
  maximized: boolean;
  terminal: boolean;
  surfaces: readonly Surface[];
  active: string | null;
  /** Null while nobody resized it for this chat. */
  width: number | null;
  /** The user closed the subagents of this chat, so they do not open by themselves again. */
  agentsClosed: boolean;
}

const closed: PanelState = { open: false, maximized: false, terminal: false, surfaces: [], active: null, width: null, agentsClosed: false };
// The chats visited last keep their panels.
const LIMIT = 100;
const states = signal<ReadonlyMap<string, PanelState>>(new Map());
const reopen: { key: string; surface: Surface }[] = [];
const version = signal(0);

/**
 * Of the main window: null on pages without panels, and for a chat that is in a window of its own. An unsent one has
 * the key of the chat it will be.
 */
const mainKey = computed(() => {
  const at = route();
  if (at.name === "chat") return hasWindow(at.chat) ? null : chatKey(at.chat);
  if (at.name === "draft") return chatKey(newChat(at));
  if (at.name !== "home") return null;
  // It shows the unsent chat of the first project.
  const first = firstProject();
  return first ? chatKey(newChat({ server: first.server, projectId: first.id })) : "home";
});

const Place = context<"main" | { chat: ChatRef } | null>(null);
/** Around what belongs to one window: its panels are those of the main window or of a popped-out chat. */
export const PanelsOf = Place.Provider;
let meant: string | null = null;

/** Runs something for the panels of a chat or draft that may not be in front, as when its server reports a change. */
export function onPanelsOf<T>(key: string, run: () => T): T {
  // What shows the panels hears of a change only after this: until then it would read those of the chat meant here.
  return batch(() => {
    const before = meant;
    meant = key;
    try {
      return run();
    } finally {
      meant = before;
    }
  });
}

/**
 * The chat (or draft) whose panels are meant, null on pages without panels: in a component those of its window, for
 * a press or a command those of the window in front.
 */
export const panelKey = () => {
  if (meant !== null) return meant;
  const place = Place();
  if (place && place !== "main") return chatKey(place.chat);
  const front = place ? null : popoutInFront();
  return front ? chatKey(front) : mainKey();
};

/** The chat of these panels, null for a draft. */
export const panelChat = () => {
  const place = Place();
  if (place) return place === "main" ? currentChat() : place.chat;
  return chatInFront();
};

export const panel = (): PanelState => {
  const key = panelKey();
  return (key !== null && states().get(key)) || closed;
};

/** The panel as it is now. Another object means that somebody changed it. */
export const panelNow = () => untracked(panel);

function update(key: string | null, change: (state: PanelState) => PanelState) {
  if (key === null) return;
  const next = new Map(untracked(states));
  const state = change(next.get(key) ?? closed);
  next.delete(key);
  next.set(key, state);
  if (next.size > LIMIT) next.delete(next.keys().next().value!);
  states.set(next);
  save();
}

// The terminals of the last run are gone, so are the pages of its browser.
const lasting: ReadonlySet<SurfaceKind> = new Set(["files", "file", "attachment", "diff", "subagents", "thread"]);
const KEY = "vanish.panels";
let saving: number | null = null;

const read = Storage.getItem(KEY)
  .then((text) => {
    const list: unknown = text ? JSON.parse(text) : [];
    if (!Array.isArray(list)) return;
    // On a phone a panel is a page of its own, and a chat opens as itself.
    const stored = (list as [string, PanelState][]).map(([key, state]): [string, PanelState] => [key, onePage() ? { ...state, open: false } : state]);
    states.set(new Map([...stored, ...untracked(states)]));
  })
  .catch((error) => console.warn("the open panels could not be read", error));

export async function hasDraftPanels(key: string) {
  await read;
  const state = untracked(states).get(key);
  return !!state && (state.terminal || state.surfaces.length > 0);
}

function save() {
  if (saving !== null) return;
  saving = setTimeout(() => {
    saving = null;
    const list = [...untracked(states)].flatMap(([key, state]): [string, PanelState][] => {
      const surfaces = state.surfaces.filter((surface) => lasting.has(surface.kind)).map(({ place: _, ...surface }) => surface);
      const { width, agentsClosed } = state;
      if (surfaces.length === 0) return width === null && !agentsClosed ? [] : [[key, { ...closed, width, agentsClosed }]];
      const active = surfaces.some((surface) => surface.id === state.active) ? state.active : surfaces[0]!.id;
      return [[key, { ...closed, open: state.open, surfaces, active, width, agentsClosed }]];
    });
    void read.then(() => Storage.setItem(KEY, JSON.stringify(list))).catch((error) => console.warn("the open panels could not be saved", error));
  }, 400);
}

const here = (change: (state: PanelState) => PanelState) => update(untracked(panelKey), change);

// What the user opens takes the keyboard. What comes along with a chat leaves it to the message.
let opening = false;
/** Whether the user opens a panel or the terminals in this very turn. */
export const isOpening = () => opening;
function byHand() {
  opening = true;
  setTimeout(() => (opening = false), 0);
}

interface OpenSurfaceOptions {
  resource?: string;
  title?: string;
  chat?: ChatRef;
  preview?: boolean;
  place?: Omit<NonNullable<Surface["place"]>, "request">;
  /** The tab whose place it takes. */
  replaces?: string;
  /** Nobody asked for it, so the keyboard stays where it is. */
  byItself?: boolean;
}

let request = 0;

export function openSurface(kind: SurfaceKind, options: OpenSurfaceOptions = {}) {
  if (!options.byItself) byHand();
  const resource = options.chat ? chatKey(options.chat) : options.resource;
  const id = resource ? `${kind}:${resource}` : kind;
  here((state) => {
    const known = state.surfaces.find((item) => item.id === id);
    const surface: Surface = {
      id,
      kind,
      title: options.title ?? surfaceKinds[kind].title,
      resource: options.resource,
      chat: options.chat,
      // A tab that was kept stays kept.
      preview: options.preview === true && (!known || known.preview === true),
      place: options.place && { ...options.place, request: ++request },
    };
    const gives = known ? known.id : (surface.preview && state.surfaces.find((item) => item.kind === kind && item.preview)?.id) || options.replaces;
    const at = state.surfaces.findIndex((item) => item.id === gives);
    const surfaces = at < 0 ? [...state.surfaces, surface] : state.surfaces.map((item, index) => (index === at ? surface : item));
    return { ...state, open: true, active: id, surfaces: surfaces.filter((item) => item === surface || (item.id !== options.replaces && item.id !== id)) };
  });
}

/** Makes a tab in italics one that stays. */
export const keepSurface = (id: string) =>
  here((state) =>
    state.surfaces.some((item) => item.id === id && item.preview)
      ? { ...state, surfaces: state.surfaces.map((item) => (item.id === id ? { ...item, preview: false } : item)) }
      : state,
  );

export const moveSurface = (id: string, to: number) =>
  here((state) => {
    const surface = state.surfaces.find((item) => item.id === id);
    if (!surface) return state;
    const rest = state.surfaces.filter((item) => item !== surface);
    return { ...state, surfaces: [...rest.slice(0, to), { ...surface, preview: false }, ...rest.slice(to)] };
  });

/**
 * Gives a kind the tabs that are there: gone ones leave, new ones come last, and the panel stays closed. `instead`
 * names what is shown after a gone tab, else its neighbor is.
 */
export const syncSurfaces = (kind: SurfaceKind, there: readonly { resource: string; title: string }[], instead?: ReadonlyMap<string, string>) =>
  here((state) => {
    const fresh = new Map(there.map((item) => [item.resource, item]));
    const kept = state.surfaces.flatMap((surface) => {
      if (surface.kind !== kind || surface.resource === undefined) return [surface];
      const item = fresh.get(surface.resource);
      fresh.delete(surface.resource);
      if (!item) return [];
      return [item.title === surface.title ? surface : { ...surface, title: item.title }];
    });
    if (fresh.size === 0 && kept.length === state.surfaces.length && kept.every((surface, at) => surface === state.surfaces[at])) return state;
    const surfaces: readonly Surface[] = [...kept, ...[...fresh.values()].map((item) => ({ id: `${kind}:${item.resource}`, kind, ...item }))];
    const has = (id: string | null | undefined) => surfaces.some((surface) => surface.id === id);
    const at = state.surfaces.findIndex((surface) => surface.id === state.active);
    const next = instead?.get(state.surfaces[at]?.resource ?? "");
    let active = state.active;
    if (active === null) active = state.open ? null : surfaces.at(-1)!.id;
    else if (!has(active)) active = next && has(`${kind}:${next}`) ? `${kind}:${next}` : (surfaces[Math.min(at, surfaces.length - 1)]?.id ?? null);
    return { ...state, surfaces, active, open: state.open && surfaces.length > 0 };
  });

/** Tabs whose files have text that is not written yet. */
const unsaved = signal<ReadonlySet<string>>(new Set());
export const isUnsaved = (id: string) => unsaved().has(id);
export function markUnsaved(id: string, on: boolean) {
  if (untracked(unsaved).has(id) === on) return;
  const next = new Set(untracked(unsaved));
  if (on) next.add(id);
  else next.delete(id);
  unsaved.set(next);
}

export function activateSurface(id: string) {
  byHand();
  here((state) => ({ ...state, active: id }));
}

export function closeSurface(id: string) {
  const key = untracked(panelKey);
  const chat = untracked(panel).surfaces.find((item) => item.id === id && item.kind === "thread")?.chat;
  // A side chat that nobody wrote in goes with its tab.
  if (chat && !Live.fixtures()) ChatAlone.close(chat.server, chat.thread).catch((error) => console.warn("a side chat stays although its tab is closed", error));
  here((state) => {
    const at = state.surfaces.findIndex((item) => item.id === id);
    if (at < 0) return state;
    reopen.push({ key: key!, surface: state.surfaces[at]! });
    if (reopen.length > 10) reopen.shift();
    version.set(untracked(version) + 1);
    const surfaces = state.surfaces.filter((item) => item.id !== id);
    const active = state.active === id ? (surfaces[Math.min(at, surfaces.length - 1)]?.id ?? null) : state.active;
    return { ...state, surfaces, active, agentsClosed: state.agentsClosed || id === "subagents" };
  });
}

export function closeSurfaces(ids: readonly string[]) {
  for (const id of ids) closeSurface(id);
  if (untracked(panel).surfaces.length === 0) setPanelOpen(false);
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

/** Closes the panel of a chat that is not on screen any more. */
export function closePanel(key: string) {
  if (untracked(states).get(key)?.open) update(key, (state) => ({ ...state, open: false, maximized: false }));
}

/** Shows the empty panel's list, or the surface that was open. */
export function setPanelOpen(open: boolean) {
  if (open) byHand();
  here((state) => ({ ...state, open, maximized: open && state.maximized, agentsClosed: state.agentsClosed || (!open && state.surfaces.some((item) => item.kind === "subagents")) }));
}
export const togglePanel = () => setPanelOpen(!untracked(panel).open);
export const toggleMaximized = () => here((state) => ({ ...state, open: true, maximized: !state.maximized }));
/** Back to the list of surfaces without closing any. */
export const showSurfaceList = () => here((state) => ({ ...state, open: true, active: null }));

/** One width for all chats, or one for each: as the setting says. */
export const panelWidth = () => (!setting("sharedPanelWidth") && panel().width) || setting("rightPanelWidth");
export const setPanelWidth = (width: number) => (setting("sharedPanelWidth") ? setSetting("rightPanelWidth", width) : here((state) => ({ ...state, width })));

/** The terminals under the chat; on a phone they are a page like the other panels. */
export function setTerminalOpen(open: boolean) {
  if (open) byHand();
  if (!onePage()) here((state) => ({ ...state, terminal: open }));
  else if (open) openSurface("terminal");
  else closeSurface("terminal");
}
export const toggleTerminal = () => setTerminalOpen(!untracked(panel).terminal);

/** What a surface gives its page. Only a phone has these pages. */
function byPage<T>() {
  const given = signal<ReadonlyMap<string, T>>(new Map());
  return {
    of: (id: string) => given().get(id),
    provide(id: string, value: T) {
      if (!onePage()) return;
      given.set(new Map(untracked(given)).set(id, value));
      cleanup(() => {
        if (untracked(given).get(id) !== value) return;
        const rest = new Map(untracked(given));
        rest.delete(id);
        given.set(rest);
      });
    },
  };
}

/** What a panel shows at the end of its page's header. */
const pageActions = byPage<() => JSX.Element>();
export const pageActionsOf = pageActions.of;
export const providePageActions = pageActions.provide;

/** The step back inside a panel, or null when back leaves it. */
const pageBacks = byPage<() => (() => void) | null>();
export const pageBackOf = pageBacks.of;
export const providePageBack = pageBacks.provide;
