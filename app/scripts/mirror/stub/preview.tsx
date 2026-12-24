// A browser that is not there, as `src/preview/sample.rs` does with invented data: every address
// shows one picture, and its path says what else happens.
import { effect, Image, signal, untracked, View } from "nsh";
import picture from "./browser-page.jpeg";

export type BrowserPhase = "empty" | "loading" | "loaded" | "failed" | "file";
export type BrowserAppearance = "system" | "light" | "dark";
export type BrowserSearch = "duckduckgo" | "google" | "bing" | "brave" | "kagi" | "ecosia" | "custom";
export interface BrowserSize { width: number; height: number; device?: string | null }
export interface BrowserFile { id: string; name: string }
export interface BrowserFailure { code: number; name: string; file?: BrowserFile | null }
export interface BrowserTab {
  id: string; phase: BrowserPhase; url: string; title: string; failure?: BrowserFailure | null; back: boolean; forward: boolean;
  size?: BrowserSize | null; zoom: number; appearance: BrowserAppearance; profile: string; quiet: boolean;
}
export interface BrowserTabList { ready: boolean; current: boolean; error?: string | null; tabs: BrowserTab[] }
export interface BrowserReveal { tab: string; force: boolean }
export interface BrowserClosed { tab: string; opener?: string | null }
export interface BrowserNews { revealed: BrowserReveal[]; closed: BrowserClosed[] }
export interface BrowserStart { url?: string | null; size?: BrowserSize | null; zoom?: number | null; appearance?: BrowserAppearance | null; profile?: string | null; reveal: boolean }
export interface BrowserAdjustment { zoom?: number | null; appearance?: BrowserAppearance | null; hardReload?: boolean | null; clear?: "cookies" | "cache" | null }
export interface BrowserDevice { id: string; name: string; kind: "phone" | "tablet"; width: number; height: number }
export interface BrowserVisit { url: string; key: string; label: string }
export interface BrowserProfileRow { id: string; name: string; incognito: boolean }
export interface BrowserServer { program?: string | null; place: string; url: string }
export interface BrowserSetup { need: "sandbox" | "libraries"; command: string }
export interface BrowserDialog { id: string; kind: "alert" | "confirm" | "prompt" | "leave" | "signIn"; message: string; text: string }
export interface BrowserAnswer { accept: boolean; text?: string | null; name?: string | null; password?: string | null }
export interface BrowserChooser { id: string; multiple: boolean; endings: string[] }
export interface BrowserMenu { id: string; options: { label: string; disabled: boolean }[]; selected: number; x: number; y: number; width: number; height: number }
export type BrowserNoteTool = "select" | "region" | "draw" | "erase";
export interface BrowserNoteMarks { tool: BrowserNoteTool; elements: number; regions: number; strokes: number; first?: string | null; style: { property: string; value: string }[] }
export interface BrowserNote { pageUrl: string; pageTitle?: string | null; summary: string; details: unknown; picture?: Uint8Array | null }
export interface BrowserFound { query: string; count: number; at: number; more: boolean }
export type BrowserConsoleLevel = "error" | "warning" | "info" | "debug";
export interface BrowserConsoleLine { number: number; level: BrowserConsoleLevel; text: string; place?: string | null }
export interface BrowserShot { name: string; bytes: Uint8Array }
export interface BrowserPlace { x: number; y: number; link?: string | null; image?: string | null; selected: boolean; editable: boolean }
export type BrowserEdit = "cut" | "copy" | "paste" | "selectAll";
export interface BrowserPageState {
  link: "connecting" | "live" | "gone" | "unavailable" | "setup"; message?: string | null; setup?: BrowserSetup | null;
  controller?: "you" | "agent" | "other" | "nobody" | null; canOperate: boolean; dialog?: BrowserDialog | null; chooser?: BrowserChooser | null;
  menu?: BrowserMenu | null; note?: BrowserNoteMarks | null; found?: BrowserFound | null; recording: boolean; drawn: boolean; stalled: boolean; ratio?: number | null;
}
export interface BrowserPointer { x: number; y: number; click: boolean }
export interface BrowserDownload { id: string; name: string; bytes: number }
export interface BrowserPageViewRef {
  focus(): void; navigate(url: string): boolean; go(delta: number): void; reload(): void; stop(): void; takeControl(): void; releaseControl(): void;
  answer(answer: BrowserAnswer): void; choose(menu: string, option: number): void; note(tool: BrowserNoteTool | null): void; noteStyle(property: string, value: string): void; noteDone(): void; retry(): void;
  edit(edit: BrowserEdit): void; find(query: string, step: number): boolean; shoot(): boolean; record(on: boolean): boolean; console(on: boolean): void;
}

interface Chat { tabs: BrowserTab[]; listeners: Set<(news: BrowserNews) => void> }
const chats = new Map<string, Chat>();
const pages = new Map<string, BrowserPageState>();
const changed = signal(0);
let next = 1;

const live: BrowserPageState = { link: "live", controller: "you", canOperate: true, recording: false, drawn: true, stalled: false, ratio: 1000 / 640 };
const nothing: BrowserPageState = { link: "connecting", canOperate: false, recording: false, drawn: false, stalled: false };
const special: Record<string, Partial<BrowserPageState>> = {
  alert: { dialog: { id: "1", kind: "alert", message: "The order was saved.", text: "" } },
  ask: { dialog: { id: "1", kind: "prompt", message: "Name the new order", text: "H-2046" } },
  "sign-in": { dialog: { id: "1", kind: "signIn", message: "http://localhost:5173 asks for a username and password.", text: "" } },
  files: { chooser: { id: "1", multiple: true, endings: ["csv"] } },
  berths: { menu: { id: "1", options: [{ label: "All berths", disabled: false }, { label: "Berth 1", disabled: false }, { label: "Berth 2", disabled: true }], selected: 0, x: 40, y: 60, width: 120, height: 24 } },
  agent: { controller: "agent" },
  other: { controller: "other" },
  watch: { controller: "nobody", canOperate: false },
  still: { stalled: true, drawn: false },
  broken: { ...nothing, link: "unavailable", controller: null, message: "The browser is being installed." },
  bare: { ...nothing, link: "setup", controller: null, setup: { need: "libraries", command: "sudo apt-get install -y libnss3 libgbm1" } },
};

function go(tab: BrowserTab, url: string): BrowserTab {
  const path = url.replace(/^[a-z]+:\/\/[^/]*\/?/i, "");
  pages.set(tab.id, { ...live, ...special[path] });
  const back = tab.phase !== "empty";
  const base = { ...tab, url, back, title: "", failure: null };
  if (path === "slow") return { ...base, phase: "loading" };
  if (path === "down") return { ...base, phase: "failed", failure: { code: -102, name: "ERR_CONNECTION_REFUSED" } };
  if (path === "file") return { ...base, phase: "file", failure: { code: -3, name: "ERR_ABORTED", file: { id: "download_1", name: "orders.csv" } } };
  return { ...base, phase: "loaded", title: "Orders" };
}

const chatOf = (server: string, thread: string) => {
  const key = `${server}/${thread}`;
  if (!chats.has(key)) chats.set(key, { tabs: [], listeners: new Set() });
  return chats.get(key)!;
};
const tell = (chat: Chat, news: Partial<BrowserNews> = {}) => {
  changed.update((n) => n + 1);
  for (const listener of [...chat.listeners]) listener({ revealed: [], closed: [], ...news });
};
const change = (chat: Chat, id: string, edit: (tab: BrowserTab) => BrowserTab) => {
  chat.tabs = chat.tabs.map((tab) => (tab.id === id ? edit(tab) : tab));
  tell(chat);
};
const update = (tab: string, edit: Partial<BrowserPageState>) => {
  pages.set(tab, { ...(pages.get(tab) ?? nothing), ...edit });
  changed.update((n) => n + 1);
};

const consoleLines: BrowserConsoleLine[] = [
  { number: 1, level: "info", text: "42 orders loaded", place: "http://localhost:5173/src/orders.js:18:11" },
  { number: 2, level: "debug", text: "{page: 1, size: 50}", place: "http://localhost:5173/src/orders.js:19:11" },
  { number: 3, level: "warning", text: "Berth 2 has no crane", place: "http://localhost:5173/src/berths.js:7:13" },
  { number: 4, level: "error", text: "Uncaught TypeError: Cannot read properties of undefined (reading 'crane')\n    at free (http://localhost:5173/src/berths.js:12:31)\n    at http://localhost:5173/src/orders.js:24:5", place: "http://localhost:5173/src/berths.js:12:31" },
  { number: 5, level: "error", text: "Failed to load resource: the server responded with a status of 404 (Not Found)", place: "http://localhost:5173/api/tides:1" },
];
/** The tabs whose console was told. */
const consoleTold = new Set<string>();

const noMarks = { elements: 0, regions: 0, strokes: 0, first: null, style: [] };
/** A press with a tool, wherever it is. */
const mark = (marks: BrowserNoteMarks): BrowserNoteMarks => {
  if (marks.tool === "select") return { ...marks, elements: 1, first: "button.primary", style: [{ property: "color", value: "rgb(255, 255, 255)" }, { property: "font-size", value: "14px" }] };
  if (marks.tool === "region") return { ...marks, regions: marks.regions + 1 };
  if (marks.tool === "draw") return { ...marks, strokes: marks.strokes + 1 };
  return { tool: marks.tool, ...noMarks };
};

export class BrowserTabs {
  private chat: Chat;
  constructor(server: string, thread: string) {
    this.chat = chatOf(server, thread);
  }
  now(): BrowserTabList {
    return { ready: true, current: true, error: null, tabs: this.chat.tabs };
  }
  onChange(listener: (news: BrowserNews) => void) {
    this.chat.listeners.add(listener);
    return () => this.chat.listeners.delete(listener);
  }
  retry() {}
  async open(start: BrowserStart): Promise<string> {
    const id = `tab_${next++}`;
    const empty: BrowserTab = { id, phase: "empty", url: "", title: "", back: false, forward: false, size: start.size, zoom: start.zoom ?? 1, appearance: start.appearance ?? "system", profile: start.profile ?? "default", quiet: false };
    pages.set(id, live);
    this.chat.tabs = [...this.chat.tabs, start.url ? go(empty, start.url) : empty];
    tell(this.chat, start.reveal ? { revealed: [{ tab: id, force: false }] } : {});
    return id;
  }
  async resize(tab: string, size: BrowserSize | null): Promise<void> {
    change(this.chat, tab, (now) => ({ ...now, size }));
  }
  async adjust(tab: string, edit: BrowserAdjustment): Promise<void> {
    change(this.chat, tab, (now) => ({ ...now, zoom: edit.zoom ?? now.zoom, appearance: edit.appearance ?? now.appearance }));
  }
  async close(tab: string): Promise<void> {
    this.chat.tabs = this.chat.tabs.filter((now) => now.id !== tab);
    tell(this.chat, { closed: [{ tab, opener: null }] });
  }
}

export class BrowserServers {
  constructor(_server: string, _project: string | null) {}
  now(): BrowserServer[] {
    return [{ program: "node", place: "localhost:5173", url: "http://localhost:5173/" }, { program: null, place: "localhost:8080", url: "http://localhost:8080/" }];
  }
  onChange(_listener: (servers: BrowserServer[]) => void) {
    return () => {};
  }
}

const device = (id: string, name: string, kind: "phone" | "tablet", width: number, height: number): BrowserDevice => ({ id, name, kind, width, height });
export const Browser = {
  devices: () => [device("iphone-se", "iPhone SE", "phone", 375, 667), device("pixel-7", "Pixel 7", "phone", 412, 915), device("ipad-mini", "iPad Mini", "tablet", 768, 1024)],
  zoomSteps: () => [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5],
  address(text: string, _search: BrowserSearch, _custom: string) {
    if (/^[a-z][a-z0-9+.-]*:/i.test(text) && !/^https?:/i.test(text) && !/^localhost:/i.test(text)) throw new Error("Enter an http or https URL.");
    if (/^https?:/i.test(text)) return text;
    return /^(localhost|127\.)|\.[a-z]+/i.test(text) ? `http://${text}` : `https://duckduckgo.com/?q=${encodeURIComponent(text)}`;
  },
  canSearch: (template: string) => /^https?:.*%s/.test(template),
  visit(address: string): BrowserVisit | null {
    return /^https?:/i.test(address) ? { url: address, key: address.replace("127.0.0.1", "localhost"), label: address.replace(/^https?:\/\//, "").replace(/\/$/, "") } : null;
  },
  isOnlyThere: (_server: string, _url: string) => false,
  async reportProfiles(_server: string, _profiles: BrowserProfileRow[], _first: string, _frameRate: number): Promise<void> {},
  async clearProfile(_server: string, _profile: string): Promise<void> {},
  async saveFile(_server: string, _thread: string, _tab: string, _file: string, _target: string): Promise<void> {},
  async giveFiles(_server: string, _thread: string, tab: string, _chooser: string, _files: string[]): Promise<void> {
    update(tab, { chooser: null });
  },
};

export function BrowserPageView(props: {
  class?: string;
  ref?: (view: BrowserPageViewRef) => void;
  server?: string;
  thread?: string;
  tab?: string;
  followSize?: boolean;
  onState?: (state: BrowserPageState) => void;
  onPointer?: (event: BrowserPointer) => void;
  onPopup?: (event: { tab: string }) => void;
  onDownload?: (event: BrowserDownload) => void;
  onNote?: (event: BrowserNote) => void;
  onShot?: (event: BrowserShot) => void;
  onProblem?: (event: { message: string }) => void;
  onConsole?: (event: { lines: BrowserConsoleLine[] }) => void;
  onPlace?: (event: BrowserPlace) => void;
  onLeave?: () => void;
}) {
  const state = () => (changed(), pages.get(props.tab ?? "") ?? nothing);
  let box: { focus(): void } | null = null;
  effect(() => {
    const now = state();
    queueMicrotask(() => props.onState?.(now));
  });
  untracked(() => props.ref)?.({
    focus: () => box?.focus(),
    navigate(url) {
      change(chatOf(props.server!, props.thread!), props.tab!, (tab) => go(tab, url));
      return true;
    },
    go() {},
    reload() {},
    stop: () => change(chatOf(props.server!, props.thread!), props.tab!, (tab) => ({ ...tab, phase: "loaded" })),
    takeControl: () => update(props.tab!, { controller: "you" }),
    releaseControl: () => update(props.tab!, { controller: "nobody" }),
    answer: () => update(props.tab!, { dialog: null }),
    choose: () => update(props.tab!, { menu: null }),
    note: (tool) => update(props.tab!, { note: tool && { ...(untracked(state).note ?? noMarks), tool } }),
    noteStyle(property, value) {
      const { note } = untracked(state);
      if (note) update(props.tab!, { note: { ...note, style: note.style.map((style) => (style.property === property ? { property, value } : style)) } });
    },
    noteDone() {
      const { note } = untracked(state);
      update(props.tab!, { note: null });
      if (!note) return;
      const parts = [note.elements && "1 selected element", note.regions && `${note.regions} marked region`, note.strokes && `${note.strokes} drawing`];
      props.onNote?.({ pageUrl: "http://localhost:5173/", pageTitle: "Orders", summary: parts.filter(Boolean).join(", "), details: {}, picture: null });
    },
    edit() {},
    find(query, step) {
      const count = query.length <= 8 ? 3 : 0;
      const now = Math.max((untracked(state).found?.at ?? 0) - 1, 0);
      update(props.tab!, { found: query ? { query, count, at: count && ((now + step + count) % count) + 1, more: false } : null });
      return true;
    },
    shoot() {
      props.onShot?.({ name: "browser-page.png", bytes: new Uint8Array([137, 80, 78, 71]) });
      return true;
    },
    record(on) {
      update(props.tab!, { recording: on });
      if (!on) props.onDownload?.({ id: "recording_1", name: "recording.webm", bytes: 184_320 });
      return true;
    },
    console(on) {
      if (!on || consoleTold.has(props.tab!)) return;
      consoleTold.add(props.tab!);
      props.onConsole?.({ lines: consoleLines });
    },
    retry: () => update(props.tab!, live),
  });
  return (
    <View
      class={props.class}
      focusable
      ref={(view) => void (box = view)}
      accessibilityLabel="Browser page"
      onAuxClick={(event) => {
        if (event.button === "right") props.onPlace?.({ x: event.position.x, y: event.position.y, link: "http://localhost:5173/berths", image: null, selected: false, editable: false });
      }}
      onPress={() => {
        const { note } = untracked(state);
        if (note) update(props.tab!, { note: mark(note) });
      }}
    >
      <Image src={picture} accessibilityLabel="Picture of the page" class="absolute inset-0 size-full object-contain" style={{ opacity: state().drawn ? 1 : 0 }} />
    </View>
  );
}
