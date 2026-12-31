// The terminals each chat has open, in the drawer and in the right panel. Kept while the app
// runs; the drawers also in the app's storage, so that tabs and splits are there again.
import { cleanup, signal, Storage, untracked } from "nsh";
import { TerminalList, type TerminalCommand } from "vanish-native";
import { chatKey, client, findThread, focusRegion, localKey, navigate, onPanelsOf, provideDraftTerminals, remembered, route, setTerminalOpen, type ChatRef } from "../../shell/api";
import { newChat } from "../../shell/new-chat";
import { add, EMPTY, terminalsOf, type Layout } from "./layout";

/** Whose terminals: a chat's, or those of the unsent chat of a project. */
export interface Home {
  /** Null while it is not sent. */
  chat: ChatRef | null;
  server: string;
  /** The same before and after it was sent. */
  thread: string;
  project: string | null;
}

export function homeOf(chat: ChatRef | null): Home {
  if (chat) return { chat, server: chat.server, thread: chat.thread, project: findThread(chat)?.projectId ?? null };
  const at = route();
  const first = client().projects()[0];
  const server = at.name === "draft" ? at.server : (first?.server ?? client().connections()[0]?.server ?? localKey());
  const project = at.name === "draft" ? at.projectId : (first?.id ?? null);
  return { chat: null, ...newChat({ server, projectId: project }), project };
}

export const homeKey = (home: Home) => chatKey(home);
export const panelKeyOf = (home: Home, surface: string) => `${homeKey(home)}#${surface}`;

/** The size of a terminal's text on a phone, where the desktop's leaves too few columns. */
export const phoneText = remembered("vanish.terminal.phone", "the size of the terminal's text", { size: 11 });
export const phoneSizes = { least: 6, most: 16 };

const STORED = "vanish.terminals";
const LIMIT = 100;

const layouts = signal<ReadonlyMap<string, Layout>>(new Map());
/** Terminals on their way out: their number is not given again before the server let go. */
const closing = signal<ReadonlySet<string>>(new Set());
const loaded = signal(false);
let reading: Promise<void> | null = null;

const drawers = () => [...untracked(layouts)].filter(([key]) => !key.includes("#"));

/** Reads the stored drawers once. Reactive: false until then. */
export function layoutsReady(): boolean {
  reading ??= Storage.getItem(STORED)
    .then((stored) => {
      if (!stored) return;
      const kept: unknown = JSON.parse(stored);
      if (Array.isArray(kept)) layouts.set(new Map([...(kept as [string, Layout][]), ...untracked(layouts)]));
    })
    .catch((error) => console.warn("the open terminals could not be read", error))
    .finally(() => loaded.set(true));
  return loaded();
}

export const layoutOf = (key: string) => layouts().get(key) ?? EMPTY;

provideDraftTerminals(async (key) => {
  layoutsReady();
  await reading;
  return untracked(layouts).has(key);
});

export function change(key: string, next: (layout: Layout) => Layout) {
  const all = untracked(layouts);
  const before = all.get(key) ?? EMPTY;
  const after = next(before);
  if (after === before) return;
  const map = new Map(all);
  map.delete(key);
  if (after.groups.length > 0) map.set(key, after);
  if (map.size > LIMIT) map.delete(map.keys().next().value!);
  layouts.set(map);
  if (!key.includes("#")) Storage.setItem(STORED, JSON.stringify(drawers())).catch((error) => console.warn("the open terminals could not be saved", error));
}

let last: { place: string; list: TerminalList } | null = null;

/** The server's list for an area on screen. The one of the last area goes on without it, so that
 *  its terminals are there at once when it only was hidden. */
export function listFor(home: Home, place: string): TerminalList {
  const list = last?.place === place ? last.list : new TerminalList(home.server, home.thread);
  if (last?.list === list) last = null;
  cleanup(() => {
    last?.list.dispose();
    last = { place, list };
  });
  return list;
}

/** The terminals of a chat that the right panel shows. */
export const inPanel = (home: Home): ReadonlySet<string> =>
  new Set([...layouts()].filter(([key]) => key.startsWith(`${homeKey(home)}#`)).flatMap(([, layout]) => terminalsOf(layout)));

const closingKey = (home: Home, terminal: string) => `${homeKey(home)}/${terminal}`;

export const closingOf = (home: Home): ReadonlySet<string> => {
  const prefix = `${homeKey(home)}/`;
  return new Set([...closing()].filter((key) => key.startsWith(prefix)).map((key) => key.slice(prefix.length)));
};

export function setClosing(home: Home, terminal: string, on: boolean) {
  const next = new Set(untracked(closing));
  if (on) next.add(closingKey(home, terminal));
  else next.delete(closingKey(home, terminal));
  closing.set(next);
}

/** Goes to a chat and shows one of its terminals in the drawer. */
export function showTerminal(chat: ChatRef, terminal: string) {
  navigate({ name: "chat", chat });
  change(chatKey(chat), (layout) => add(layout, terminal));
  onPanelsOf(chatKey(chat), () => setTerminalOpen(true));
  // A drawer that was open already.
  focusRegion("terminal");
}

/** Something to type into a terminal of a chat's drawer. */
export interface Script {
  command: TerminalCommand;
  done: () => void;
  failed: (error: unknown) => void;
}

const waiting = signal<ReadonlyMap<string, readonly Script[]>>(new Map());

/** Takes the scripts that wait for this chat's drawer. Reactive. */
export function takeScripts(home: Home): readonly Script[] {
  const mine = waiting().get(homeKey(home)) ?? [];
  if (mine.length > 0) {
    const rest = new Map(untracked(waiting));
    rest.delete(homeKey(home));
    waiting.set(rest);
  }
  return mine;
}

/**
 * Opens the drawer of the chat on screen and runs a command there, in a shell that is idle or a
 * new one. `action`: one of the project's own, not a line somebody typed. Rejects with what the
 * server said.
 */
export function runInTerminal(chat: ChatRef | null, text: string, action?: { stopOnSettle: boolean }): Promise<void> {
  const command = { text, action: action !== undefined, stopOnSettle: action?.stopOnSettle ?? false };
  return new Promise((done, failed) => {
    const key = homeKey(untracked(() => homeOf(chat)));
    waiting.set(new Map(untracked(waiting)).set(key, [...(untracked(waiting).get(key) ?? []), { command, done, failed }]));
    setTerminalOpen(true);
  });
}
