// The devices of the chat on screen: which of them it shows, and how the tabs of the panel and what floats over
// the chat keep in step with them.
import { cleanup, effect, signal, untracked, type Accessor } from "nsh";
import { Devices, type Device, type DeviceChange, type DeviceFacts, type DeviceList, type DeviceOpened, type DeviceParts } from "vanish-native";
import { attempt, draftKey, endFloat, float, floatFromPanel, floating, offerFiles, onPanelsOf, openSurface, panel, panelKey, reveal, setting, showInPanel, syncSurfaces, type ChatHome } from "../../shell/api";
import { toast } from "../../ui";

export const KIND = "device";

export interface Session {
  home: ChatHome;
  /** Of a side chat: its devices only float, because the panel has those of the other. */
  beside: boolean;
  list: Accessor<DeviceList>;
  find(device: string): Device | undefined;
  /** Looks for devices; false after a notice that it failed. */
  refresh(): Promise<boolean>;
  turnOn(agents: boolean): Promise<boolean>;
  /** Shows a device in the panel and starts it if it is off. */
  open(device: string, replaces?: string): Promise<void>;
  shutDown(devices: readonly string[]): Promise<void>;
  facts(device: string): Promise<DeviceFacts>;
  /** How the device is after the change; null after a notice that it failed. */
  change(device: string, change: DeviceChange): Promise<DeviceFacts | null>;
  parts(device: string): Promise<DeviceParts>;
  /** Puts a picture of the screen into the message being written. */
  screenshot(device: string): Promise<void>;
}

const sessions = signal<readonly Session[]>([]);
/** The devices of the chat on screen. */
export const session = () => sessions().find((item) => item.home.key === panelKey()) ?? null;

/** Closed tabs, which come back with "Reopen closed surface". */
const closed = new Set<string>();

/** Follows the devices of a chat while it is on screen. */
export function startSession(home: ChatHome, beside = false): Session {
  const devices = new Devices(home.server, home.thread);
  const list = signal(devices.now());
  const find = (device: string) => list().devices.find((item) => item.id === device);
  const nameOf = (device: string) => untracked(() => find(device)?.name) ?? device;
  const here = () => panelKey() === home.key;
  // Asked for, and not among the devices of the chat yet.
  const expected = new Set<string>();

  const session: Session = {
    home,
    beside,
    list,
    find,
    refresh: () => attempt("Could not look for devices", devices.refresh()),
    turnOn: (agents) => attempt("Could not turn on devices", devices.turnOn(agents)),
    async open(device, replaces) {
      expected.add(device);
      if (await attempt(`Could not open ${nameOf(device)}`, devices.open(device))) showInPanel(home, KIND, device, nameOf(device), replaces);
      else expected.delete(device);
    },
    async shutDown(all) {
      await Promise.all(all.map((device) => attempt(`Could not turn off ${nameOf(device)}`, devices.shutDown(device))));
    },
    facts: (device) => devices.facts(device),
    async change(device, change) {
      let facts: DeviceFacts | null = null;
      await attempt(`Could not change ${nameOf(device)}`, devices.change(device, change).then((now) => (facts = now)));
      return facts;
    },
    parts: (device) => devices.parts(device),
    async screenshot(device) {
      const name = nameOf(device);
      const take = devices.screenshot(device).then((bytes) => {
        offerFiles(draftKey({ chat: home.chat, server: home.server, projectId: home.project }), [{ name: `${name}.png`, bytes }]);
        toast({ id: "device.screenshot", title: `Screenshot of ${name} added to the message` });
      });
      await attempt("Could not take a screenshot", take);
    },
  };

  const sync = (news: readonly DeviceOpened[]) => {
    const now = list();
    if (!now.ready || !here()) return;
    // First, so that a device floats before it has a tab in the panel.
    for (const { device, byAgent } of news) {
      if (!byAgent) continue;
      if (beside) {
        if (setting("browserAutoShowFloatingPreview")) float(home, KIND, device);
      } else if (setting("browserAutoShowFloatingPreview")) reveal(home, KIND, device, false);
      else showInPanel(home, KIND, device, nameOf(device));
    }
    for (const device of now.shown) expected.delete(device);
    if (!beside) syncSurfaces(KIND, [...now.shown, ...expected].map((device) => ({ resource: device, title: nameOf(device) })));
    const over = floating(home, KIND);
    if (over !== null && !now.shown.includes(over)) endFloat(home, KIND);
  };

  devices.onChange((news) => {
    list.set(devices.now());
    onPanelsOf(home.key, () => untracked(() => sync(news)));
  });
  list.set(devices.now());
  untracked(() => sync([]));
  if (beside) return session;

  // Closing a tab of the panel takes the device out of the chat; it stays on.
  let placed: ReadonlySet<string> = new Set();
  effect(() => {
    if (!here()) return;
    const surfaces = panel().surfaces.filter((surface) => surface.kind === KIND && surface.resource !== undefined);
    const shown = new Set(surfaces.map((surface) => surface.resource!));
    untracked(() => {
      const known = list().shown;
      for (const device of placed) {
        if (shown.has(device) || !known.includes(device)) continue;
        closed.add(`${home.key}/${device}`);
        void attempt(`Could not close ${nameOf(device)}`, devices.close(device));
      }
      for (const device of shown) if (closed.delete(`${home.key}/${device}`) && !known.includes(device)) void session.open(device);
      placed = shown;
    });
  });

  floatFromPanel(home, KIND, (device) => find(device)?.phase === "ready");

  sessions.set([...untracked(sessions), session]);
  cleanup(() => sessions.set(untracked(sessions).filter((item) => item !== session)));
  return session;
}

/** The tab with all devices. */
export const showAll = () => openSurface(KIND);
