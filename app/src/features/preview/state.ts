// The browser of the chat on screen: its tabs, which of them floats over the chat, and how the
// panel's tabs keep in step with them.
import { cleanup, effect, signal, untracked, type Accessor } from "nsh";
import { BrowserTabs, type BrowserAdjustment, type BrowserNews, type BrowserSize, type BrowserStart, type BrowserTab, type BrowserTabList } from "vanish-native";
import { activateSurface, attempt, firstBrowserProfile, INCOGNITO_PROFILE, onPanelsOf, openSurface, panel, panelKey, setPanelOpen, setting, syncSurfaces, type ChatRef } from "../../shell/api";
import { visited } from "./history";

/** Whose browser: a chat's, or that of the new chat of a project. */
export interface Home {
  /** The panels it belongs to. */
  key: string;
  /** Null until the new one is sent. */
  readonly chat: ChatRef | null;
  server: string;
  thread: string;
  project: string | null;
}

/**
 * Whose pages they are: those of the chat on screen, those of a side chat, which only float because the panel has
 * those of the other, or one that has a window of its own.
 */
export type Role = "chat" | "beside" | "window";

export interface Session {
  home: Home;
  role: Role;
  /** The project its pages are remembered for. */
  history: string;
  list: Accessor<BrowserTabList>;
  find(tab: string): BrowserTab | undefined;
  retry(): void;
  /** Opens a tab as the settings say; null after a notice that it failed. */
  open(start?: Partial<BrowserStart>): Promise<string | null>;
  resize(tab: string, size: BrowserSize | null): Promise<boolean>;
  adjust(tab: string, change: BrowserAdjustment): void;
  close(tab: string): void;
}

/** The floating player over a chat. */
export interface Float {
  /** The chat of the tab: the one on screen, or one beside it. */
  thread: string;
  tab: string;
  width: number | null;
  at: { x: number; y: number } | null;
}

const KIND = "preview";
export const surfaceId = (tab: string) => `${KIND}:${tab}`;

const sessions = signal<readonly Session[]>([]);
/** The browser of the chat on screen. */
export const session = () => sessions().find((item) => item.home.key === panelKey()) ?? null;

const floats = signal<ReadonlyMap<string, Float>>(new Map());
export function floating(home: Home) {
  const now = floats().get(home.key);
  return now?.thread === home.thread ? now : null;
}

export function changeFloat(home: Home, change: Partial<Float>) {
  const now = untracked(floats).get(home.key);
  if (now) floats.set(new Map(untracked(floats)).set(home.key, { ...now, ...change }));
}

/** Shows a tab over the chat, where the player was. */
export function float(home: Home, tab: string) {
  const now = untracked(floats).get(home.key);
  floats.set(new Map(untracked(floats)).set(home.key, { width: now?.width ?? null, at: now?.at ?? null, thread: home.thread, tab }));
}

export function endFloat(home: Home) {
  if (!untracked(() => floating(home))) return;
  const next = new Map(untracked(floats));
  next.delete(home.key);
  floats.set(next);
}

/** What a closed tab showed, for "Reopen closed surface". */
const closed = new Map<string, Partial<BrowserStart>>();
const CLOSED = 20;

export const titleOf = (tab: BrowserTab) => tab.title || (tab.phase === "empty" ? "New tab" : tab.url.replace(/^https?:\/\//, "").replace(/\/$/, "")) || "New tab";

/** A tab as another one is, for a new one like it. */
export const like = (tab: BrowserTab): Partial<BrowserStart> => ({ url: tab.url || undefined, size: tab.size, zoom: tab.zoom, appearance: tab.appearance, profile: tab.profile });

/** Shows a tab in the panel. */
export function showInPanel(home: Home, tab: string, title: string, replaces?: string) {
  openSurface(KIND, { resource: tab, title, replaces });
  endFloat(home);
}

/** Follows the tabs of a chat for as long as its owner is there. */
export function startSession(home: Home, role: Role = "chat", onNews?: (news: BrowserNews) => void): Session {
  const tabs = new BrowserTabs(home.server, home.thread);
  const list = signal(tabs.now());
  const history = `${home.server}/${home.project ?? ""}`;
  const find = (tab: string) => list().tabs.find((item) => item.id === tab);
  const here = () => panelKey() === home.key;
  const surfaces = () => panel().surfaces.filter((surface) => surface.kind === KIND && surface.resource !== undefined);

  const session: Session = {
    home,
    role,
    history,
    list,
    find,
    retry: () => tabs.retry(),
    async open(start = {}) {
      const defaults = untracked(() => ({
        size: setting("browserDefaultViewport"),
        zoom: setting("browserDefaultZoomFactor"),
        appearance: setting("browserDefaultAppearance"),
        profile: firstBrowserProfile(),
      }));
      let tab: string | null = null;
      const opening = tabs.open({ ...defaults, reveal: false, ...start }).then((id) => (tab = id));
      return (await attempt("Unable to open browser", opening)) ? tab : null;
    },
    resize: (tab, size) => attempt("Unable to change the browser tab", tabs.resize(tab, size)),
    adjust: (tab, change) => void attempt("Unable to change the browser tab", tabs.adjust(tab, change)),
    close(tab) {
      const gone = untracked(() => find(tab));
      if (gone) {
        closed.set(`${home.key}/${tab}`, like(gone));
        if (closed.size > CLOSED) closed.delete(closed.keys().next().value!);
      }
      void attempt("Unable to close the browser tab", tabs.close(tab));
    },
  };

  const reveal = (news: BrowserNews) => {
    for (const { tab, force } of news.revealed) {
      if (!setting("browserAutoShowFloatingPreview") && !force) continue;
      const known = role === "chat" && surfaces().some((surface) => surface.resource === tab);
      if (known && force) {
        activateSurface(surfaceId(tab));
        setPanelOpen(true);
      } else if (!known || !panel().open) float(home, tab);
    }
  };

  // What the pages showed last: a page that was there before the app looked, or came while
  // another chat was on screen, is no visit.
  const seen = new Map<string, string>();
  const remember = (now: BrowserTabList) => {
    for (const tab of now.tabs) {
      // The address of a file on the server is good for a while only.
      if (tab.phase !== "loaded" || tab.profile === INCOGNITO_PROFILE || tab.url.includes("/api/assets/")) continue;
      const page = JSON.stringify([tab.url, tab.title]);
      if (seen.get(tab.id) === page) continue;
      if (counting) visited(history, tab.url, tab.title);
      seen.set(tab.id, page);
    }
  };
  let counting = false;

  const sync = (news: BrowserNews) => {
    const now = list();
    if (!now.ready || !here()) return;
    // First, so that a tab floats before it has a tab in the panel.
    reveal(news);
    const openers = new Map(news.closed.flatMap(({ tab, opener }) => (opener ? [[tab, opener] as const] : [])));
    if (role === "chat") syncSurfaces(KIND, now.tabs.filter((tab) => !tab.quiet).map((tab) => ({ resource: tab.id, title: titleOf(tab) })), openers);
    const shown = floating(home);
    if (shown && !now.tabs.some((tab) => tab.id === shown.tab)) {
      const opener = openers.get(shown.tab);
      if (opener) float(home, opener);
      else endFloat(home);
    }
    remember(now);
    counting = now.current;
  };

  tabs.onChange((news) => {
    list.set(tabs.now());
    if (role === "window") onNews?.(news);
    else onPanelsOf(home.key, () => untracked(() => sync(news)));
  });
  list.set(tabs.now());
  if (role === "window") return session;
  untracked(() => sync({ revealed: [], closed: [] }));

  if (role === "beside") return session;

  // Closing a tab of the panel closes the page; a closed tab that comes back is opened anew.
  let placed: ReadonlySet<string> = new Set();
  effect(() => {
    if (!here()) return;
    const shown = new Set(surfaces().map((surface) => surface.resource!));
    untracked(() => {
      for (const tab of placed) if (!shown.has(tab) && find(tab)) session.close(tab);
      for (const tab of shown) {
        const key = `${home.key}/${tab}`;
        const start = closed.get(key);
        if (!start || find(tab)) continue;
        closed.delete(key);
        void session.open(start).then((id) => {
          if (id) openSurface(KIND, { resource: id, replaces: surfaceId(tab) });
        });
      }
      placed = shown;
    });
  });

  // The panel and the player do not show one tab twice; the page of a panel that closes floats.
  let before: string | null = null;
  effect(() => {
    if (!here()) {
      before = null;
      return;
    }
    const now = panel();
    const active = now.surfaces.find((surface) => surface.id === now.active);
    const tab = active?.kind === KIND ? (active.resource ?? null) : null;
    untracked(() => {
      if (now.open) {
        if (tab !== null && floating(home)?.tab === tab) endFloat(home);
        before = tab;
        return;
      }
      const page = before !== null && before === tab ? find(before) : undefined;
      before = null;
      if (page && page.phase !== "empty" && setting("browserAutoShowFloatingPreview")) float(home, page.id);
    });
  });

  sessions.set([...untracked(sessions), session]);
  cleanup(() => sessions.set(untracked(sessions).filter((item) => item !== session)));
  return session;
}
