// Settings of this device, kept in the app's own storage. Server settings are not here.
import { signal, Storage, untracked } from "nsh";

export interface DeviceSettings {
  sidebarOpen: boolean;
  sidebarWidth: number;
  rightPanelWidth: number;
  terminalHeight: number;
  threadPanelOpen: boolean;
  /** Text size in percent. */
  zoom: number;
  threadPopoutWindowsEnabled: boolean;
  composerRequiresModifier: boolean;
  introSeen: boolean;
  /** The steps after the first intro are not finished. */
  firstRunPending: boolean;
  /** The sidebar as folders of projects instead of one list. */
  boringSidebarEnabled: boolean;
  boringSidebarMultilineRows: boolean;
  sidebarWorkingShelfEnabled: boolean;
  /** "updated_at", "created_at" or "manual". */
  sidebarProjectSortOrder: string;
  confirmThreadArchive: boolean;
  confirmThreadDelete: boolean;
  confirmThreadUnpin: boolean;
}

export const ZOOM = { min: 80, max: 150, step: 10 };

const defaults: DeviceSettings = {
  sidebarOpen: true,
  sidebarWidth: 256,
  rightPanelWidth: 540,
  terminalHeight: 280,
  threadPanelOpen: true,
  zoom: 100,
  threadPopoutWindowsEnabled: true,
  composerRequiresModifier: false,
  introSeen: false,
  firstRunPending: false,
  boringSidebarEnabled: false,
  boringSidebarMultilineRows: false,
  sidebarWorkingShelfEnabled: true,
  sidebarProjectSortOrder: "updated_at",
  confirmThreadArchive: false,
  confirmThreadDelete: true,
  confirmThreadUnpin: false,
};

const KEY = "vanish.settings";
const values = signal<DeviceSettings>(defaults);
const loaded = signal(false);
let pending: number | null = null;

/** The stored values that have the type of their default; anything else is ignored. */
function accept(stored: unknown): Partial<DeviceSettings> {
  if (typeof stored !== "object" || stored === null) return {};
  const result: Record<string, unknown> = {};
  for (const [key, fallback] of Object.entries(defaults)) {
    const value = (stored as Record<string, unknown>)[key];
    if (typeof value === typeof fallback && (typeof value !== "number" || Number.isFinite(value))) result[key] = value;
  }
  return result as Partial<DeviceSettings>;
}

export async function loadSettings() {
  try {
    const text = await Storage.getItem(KEY);
    if (text) values.set({ ...defaults, ...accept(JSON.parse(text)) });
  } catch (error) {
    console.warn("settings could not be read, using the defaults", error);
  }
  loaded.set(true);
}

export const settingsLoaded = loaded;

export function setting<K extends keyof DeviceSettings>(key: K): DeviceSettings[K] {
  return values()[key];
}

export function setSetting<K extends keyof DeviceSettings>(key: K, value: DeviceSettings[K]) {
  if (untracked(values)[key] === value) return;
  values.update((all) => ({ ...all, [key]: value }));
  // One write after a burst of changes, such as a drag of a pane edge.
  if (pending !== null) return;
  pending = setTimeout(() => {
    pending = null;
    void Storage.setItem(KEY, JSON.stringify(untracked(values))).catch((error) => console.warn("settings could not be saved", error));
  }, 200);
}
