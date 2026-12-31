// What features may use of the shell. New code does not import another feature.
export * from "./client";
export { APP_KEYBINDINGS, DEFAULT_KEYBINDINGS } from "./keys/defaults";
export { registerCommands, runCommand, type Command } from "./commands";
export { confirm, prompt } from "./dialogs";
export { diffColors, DiffStat } from "./DiffStat";
export * from "./contexts";
export { beginDraftEdit, draft, draftCarries, draftEdits, endDraftEdit, flushDrafts, hasUnsent, readDraft, restoreDraft, setDraft, unsentChats } from "./drafts";
export { deferPart, loadPart, readPart, writePart } from "./draft-storage";
export { holdMessage, provideDraftDiscard, readMessage, savedMessage } from "./unsent";
export { provideDraftTerminals } from "./new-chat";
export { PullRequestBadge } from "./PullRequestBadge";
export { moveTarget, MoveTarget } from "./move-target";
export { askPlace, movingAway, type MoveChoice } from "./moved";
export { chatFolder, type ChatFolderState } from "./folder";
export { copyReference } from "./copy";
export { openPrivacyPolicy } from "./privacy";
export { saveAs, shareAs } from "./copies";
export { remembered } from "./stored";
export { focusWithin, keyContext, provideKeyContext } from "./keys/context";
export { commandOn, shortcutFor } from "./keys/engine";
export { controlHeld, modHeld, shiftHeld } from "./keys/held";
export { currentChat, hasSettingsPage, navigate, replace, route, type Route, type SettingsPage } from "./navigation";
export { activateSurface, closeSurface, isOpening, keepSurface, markUnsaved, onPanelsOf, openSurface, panel, panelKey, providePageActions, providePageBack, setPanelOpen, setTerminalOpen, syncSurfaces, type Surface } from "./panels";
export { browserProfileName, browserProfiles, DEFAULT_PROFILE, firstBrowserProfile, INCOGNITO_PROFILE } from "./browser-profiles";
export { drag } from "./drag";
export { chatHomes, chatsBeside, endFloat, float, floatFromPanel, FloatingFrame, floating, homeKey, reveal, showInPanel, type ChatHome } from "./floating";
export { fitPageSize, PageSizeFields, pageSizeOf, pageSizeOption, pageSizeOptions, turnedPage, type Box } from "./browser-sizes";
export { attempt, liveList, liveValue, type LiveList } from "./live";
export { chatInFront } from "./front";
export { used } from "./in-use";
export { focusRegion, registerRegion } from "./regions";
export { clockTime, dayTime, timeAgo } from "./time";
export { chatWidths, codeFont, paletteColors, promptFont, terminalFont } from "./appearance";
export { projectGrouping, setGroupingRule } from "./grouping";
export { settingsDetails, settingsLabel, settingsNav } from "./settings-nav";
export { ReleaseNotes, UpdateButton, UpdateProgress, updateText } from "./UpdateNotice";
export { lookedForUpdate, lookForUpdate, newVersion, updatesItself, updateStep } from "./updates";
export { isUpdating, whileUpdating } from "./server-update";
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
