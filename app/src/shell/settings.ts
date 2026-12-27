// Settings of this device, kept in the app's own storage. Server settings are not here.
import { batch, signal, Storage, untracked, type Signal } from "nsh";
import { onPhone } from "../ui/form";
import type { BrowserAppearance, BrowserProfileRow, BrowserSearch, BrowserSize, SidebarGroupingRule } from "vanish-native";

export type SwipeAction = "settle" | "snooze" | "pin" | "unread" | "none";

export interface DeviceSettings {
  sidebarOpen: boolean;
  sidebarWidth: number;
  rightPanelWidth: number;
  terminalHeight: number;
  threadPanelOpen: boolean;
  /** Text size in percent. */
  zoom: number;
  threadPopoutWindowsEnabled: boolean;
  introSeen: boolean;
  /** The steps after the first intro are not finished. */
  firstRunPending: boolean;
  /** Quitting while agents work on this computer: ask, keep them working, or stop them. */
  agentsOnQuit: "ask" | "keep" | "stop";
  /** How often Ctrl+Q has to be pressed. */
  quitShortcut: "once" | "twice";

  notificationMode: "off" | "notifications" | "sound" | "notifications-and-sound";
  notificationsOnlyWhenNeeded: boolean;
  /** Notifications of the closed app on a phone. */
  noticeSound: boolean;
  inAppNotificationsEnabled: boolean;
  sidebarProjectGroupingMode: "repository" | "repository_path" | "separate";
  /** For single checkouts, in place of the mode. */
  sidebarProjectGroupingRules: readonly SidebarGroupingRule[];
  sidebarProjectSortOrder: "updated_at" | "created_at" | "manual";
  usageInSidebar: boolean;
  sidebarWorkingShelfEnabled: boolean;
  /** What a finger does to a row of the list. */
  swipeLeft: SwipeAction;
  swipeRight: SwipeAction;
  confirmThreadUnpin: boolean;
  confirmThreadArchive: boolean;
  confirmThreadDelete: boolean;
  confirmTerminalClose: boolean;
  usageLimitsShowUsed: boolean;
  timestampFormat: "locale" | "12-hour" | "24-hour";
  composerRichTextEnabled: boolean;
  sendShortcut: "enter" | "mod-enter-multiline" | "mod-enter";
  resizeImageAttachments: boolean;
  showSkillsInSlashMenu: boolean;
  followUpBehavior: "queue" | "steer";
  sideThreadOpenTarget: "panel" | "main";
  fileLinkOpenTarget: "dialog" | "panel";
  openThreadsAtLastUserMessage: boolean;
  toolCallVisibility: "showAll" | "hideSuccessful" | "hideAll" | "zen";
  screenReaderAnnouncements: "status" | "messages" | "everything";
  screenReaderWindowTitle: boolean;
  diffLayout: "stacked" | "split";
  diffIgnoreWhitespace: boolean;
  diffFilesCollapsed: boolean;
  diffColorScheme: "red-green" | "blue-orange";
  /** The changes of a turn that changed much. */
  proactivePanelsEnabled: boolean;
  proactiveSubagentsEnabled: boolean;
  /** The theme's own colors, or pure black with blue. */
  palette: "rust" | "black";
  /** In percent. */
  appearanceContrast: number;
  sharedPanelWidth: boolean;
  chatWidth: "comfortable" | "wide" | "full";
  effortDisplay: "label" | "bars";
  mathRenderingEnabled: boolean;
  persistComposerContextStrip: boolean;
  /** Empty: the app's own font. */
  fontFamilySans: string;
  fontFamilyComposer: string;
  fontFamilyCode: string;
  fontFamilyTerminal: string;
  /** Off: the code font is the terminal's too. */
  separateFonts: boolean;
  fontSizePrompt: number;
  fontSizeCode: number;
  fontSizeTerminal: number;
  wordWrap: boolean;
  /** The list has projects with their workspaces and chats; off, it is one list of chats. An older `boringSidebarEnabled`
   *  is not read: it was written as off with every other change, so that does not say that anybody chose it. */
  sidebarProjectFolders: boolean;
  sidebarThreadGroupTint: boolean;
  /** Where links of chats and terminals open. */
  browserLinkTarget: "system" | "app";
  /** Null: a new tab fills its panel. */
  browserDefaultViewport: BrowserSize | null;
  browserDefaultZoomFactor: number;
  browserDefaultAppearance: BrowserAppearance;
  browserAutoShowFloatingPreview: boolean;
  /** The user's own, beside the two that are always there. */
  browserProfiles: readonly BrowserProfileRow[];
  browserDefaultProfileId: string;
  browserSearchEngine: BrowserSearch;
  browserCustomSearchUrl: string;
  browserRecordingFrameRate: 30 | 60;
  snapShotEnabled: boolean;
  /** Heard in every program while SnapShots are on. */
  snapShotShortcut: string;
}

export const ZOOM = { min: 80, max: 150, step: 10 };

export const deviceDefaults: DeviceSettings = {
  sidebarOpen: true,
  sidebarWidth: 256,
  rightPanelWidth: 540,
  terminalHeight: 280,
  threadPanelOpen: true,
  zoom: 100,
  threadPopoutWindowsEnabled: true,
  introSeen: false,
  firstRunPending: false,
  agentsOnQuit: "ask",
  quitShortcut: "once",

  notificationMode: "off",
  notificationsOnlyWhenNeeded: false,
  noticeSound: true,
  inAppNotificationsEnabled: false,
  sidebarProjectGroupingMode: "repository",
  sidebarProjectGroupingRules: [],
  sidebarProjectSortOrder: "updated_at",
  usageInSidebar: true,
  sidebarWorkingShelfEnabled: true,
  swipeLeft: "settle",
  swipeRight: "snooze",
  confirmThreadUnpin: false,
  confirmThreadArchive: false,
  confirmThreadDelete: true,
  confirmTerminalClose: true,
  usageLimitsShowUsed: false,
  timestampFormat: "locale",
  composerRichTextEnabled: true,
  sendShortcut: "enter",
  resizeImageAttachments: true,
  showSkillsInSlashMenu: true,
  followUpBehavior: "steer",
  sideThreadOpenTarget: "panel",
  fileLinkOpenTarget: "dialog",
  openThreadsAtLastUserMessage: false,
  toolCallVisibility: "showAll",
  screenReaderAnnouncements: "status",
  screenReaderWindowTitle: false,
  diffLayout: "stacked",
  diffIgnoreWhitespace: true,
  diffFilesCollapsed: true,
  diffColorScheme: "red-green",
  proactivePanelsEnabled: false,
  proactiveSubagentsEnabled: true,
  palette: "rust",
  appearanceContrast: 100,
  sharedPanelWidth: false,
  chatWidth: "comfortable",
  effortDisplay: "label",
  mathRenderingEnabled: false,
  persistComposerContextStrip: false,
  fontFamilySans: "",
  fontFamilyComposer: "",
  fontFamilyCode: "",
  fontFamilyTerminal: "",
  separateFonts: false,
  fontSizePrompt: onPhone() ? 16 : 14,
  fontSizeCode: 13,
  fontSizeTerminal: 12,
  wordWrap: true,
  sidebarProjectFolders: true,
  sidebarThreadGroupTint: false,
  browserLinkTarget: "system",
  browserDefaultViewport: null,
  browserDefaultZoomFactor: 1,
  browserDefaultAppearance: "system",
  // On a phone it would cover the chat and stream pictures nobody asked for.
  browserAutoShowFloatingPreview: !onPhone(),
  browserProfiles: [],
  browserDefaultProfileId: "default",
  browserSearchEngine: "duckduckgo",
  browserCustomSearchUrl: "",
  browserRecordingFrameRate: 30,
  snapShotEnabled: false,
  snapShotShortcut: "mod+shift+9",
};

const KEY = "vanish.settings";
const keys = Object.keys(deviceDefaults) as (keyof DeviceSettings)[];
const signals = Object.fromEntries(keys.map((key) => [key, signal<unknown>(deviceDefaults[key])])) as Record<keyof DeviceSettings, Signal<unknown>>;
const loaded = signal(false);
let pending: number | null = null;

function snapshot(): DeviceSettings {
  const out: Record<string, unknown> = {};
  for (const key of keys) out[key] = untracked(signals[key]);
  return out as unknown as DeviceSettings;
}

function same(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && JSON.stringify(a) === JSON.stringify(b);
  return false;
}

/** The stored values that have the type of their default; anything else is ignored. */
function accept(stored: unknown): Partial<DeviceSettings> {
  if (typeof stored !== "object" || stored === null) return {};
  const result: Record<string, unknown> = {};
  for (const [key, fallback] of Object.entries(deviceDefaults)) {
    const value = (stored as Record<string, unknown>)[key];
    if (typeof value === typeof fallback && (typeof value !== "number" || Number.isFinite(value))) result[key] = value;
  }
  return result as Partial<DeviceSettings>;
}

export async function loadSettings() {
  try {
    const text = await Storage.getItem(KEY);
    batch(() => {
      if (text) {
        const next = { ...deviceDefaults, ...accept(JSON.parse(text)) };
        for (const key of keys) {
          const value = next[key];
          if (!same(untracked(signals[key]), value)) signals[key].set(value);
        }
      }
      loaded.set(true);
    });
  } catch (error) {
    console.warn("settings could not be read, using the defaults", error);
    loaded.set(true);
  }
}

export const settingsLoaded = loaded;

export function setting<K extends keyof DeviceSettings>(key: K): DeviceSettings[K] {
  return signals[key]() as DeviceSettings[K];
}

export function setSetting<K extends keyof DeviceSettings>(key: K, value: DeviceSettings[K]) {
  if (same(untracked(signals[key]), value)) return;
  signals[key].set(value);
  // One write after a burst of changes, such as a drag of a pane edge.
  if (pending !== null) return;
  pending = setTimeout(() => {
    pending = null;
    void Storage.setItem(KEY, JSON.stringify(snapshot())).catch((error) => console.warn("settings could not be saved", error));
  }, 200);
}
