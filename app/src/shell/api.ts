// What features may use of the shell. Features never import each other.
export * from "./client";
export { APP_KEYBINDINGS, DEFAULT_KEYBINDINGS } from "./keys/defaults";
export { command, listedCommands, registerCommands, runCommand, type Command } from "./commands";
export { confirm, prompt } from "./dialogs";
export { diffColors, DiffStat, shortCount } from "./DiffStat";
export * from "./contexts";
export { draft, draftCarries, draftEdits, hasUnsent, moveDraft, readDraft, setDraft, unsentChats, type UnsentChat } from "./drafts";
export { PullRequestBadge } from "./PullRequestBadge";
export { chatFolder, type ChatFolderState } from "./folder";
export { copyReference } from "./copy";
export { saveAs, shareAs } from "./copies";
export { remembered } from "./stored";
export { focusWithin, keyContext, provideKeyContext, type KeyContext } from "./keys/context";
export { commandOn, shortcutFor } from "./keys/engine";
export { controlHeld, modHeld, shiftHeld } from "./keys/held";
export { canGoBack, canGoForward, currentChat, goBack, goForward, hasSettingsPage, navigate, replace, route, settingsPages, type Route, type SettingsPage } from "./navigation";
export { activateSurface, closeSurface, isOpening, keepSurface, markUnsaved, onPanelsOf, openSurface, panel, panelKey, providePageActions, providePageBack, setPanelOpen, setTerminalOpen, syncSurfaces, type OpenSurfaceOptions, type Surface, type SurfaceKind } from "./panels";
export { browserProfileName, browserProfiles, DEFAULT_PROFILE, firstBrowserProfile, INCOGNITO_PROFILE } from "./browser-profiles";
export { drag } from "./drag";
export { chatHomes, chatsBeside, endFloat, float, floatFromPanel, FloatingFrame, floating, homeKey, reveal, showInPanel, type ChatHome } from "./floating";
export { fitPageSize, PageSizeFields, pageSizeOf, pageSizeOption, pageSizeOptions, turnedPage, type Box } from "./browser-sizes";
export { Placeholder } from "./Placeholder";
export { attempt, liveList, liveText, liveValue, type LiveList } from "./live";
export { chatInFront } from "./front";
export { focusRegion, registerRegion, type Region } from "./regions";
export { clockTime, timeAgo } from "./time";
export { chatWidths, codeFont, promptFont, terminalFont, type TextFont } from "./appearance";
export { projectGrouping, setGroupingRule } from "./grouping";
export { settingsDetails, settingsLabel, settingsNav } from "./settings-nav";
export { ReleaseNotes, UpdateButton, UpdateProgress, updateText } from "./UpdateNotice";
export { lookedForUpdate, lookForUpdate, newVersion, updatesItself, updateStep } from "./updates";
export { deviceDefaults, setSetting, setting, ZOOM, type DeviceSettings } from "./settings";

import type { ChatRef } from "./client";
import type { Surface } from "./panels";

/** What a right panel surface is given. */
export interface PanelProps {
  chat: ChatRef | null;
  surface: Surface;
}

/** What the chat and the composer are given: a chat, or a draft in a project. */
export interface ChatProps {
  chat: ChatRef | null;
  server: string;
  projectId: string | null;
  /** It stands in the right panel, beside the main chat. */
  embedded?: boolean;
  /** The keyboard is in it or in its composer, so shortcuts mean this chat. Only for one in the panel. */
  focused?: boolean;
}
