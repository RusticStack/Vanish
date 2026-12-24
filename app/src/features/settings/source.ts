// Where the pages get what is no setting: from Rust, or invented for tests and pictures.
import { Licenses, Archive, ProjectActions, ProjectDetails, ServerDiagnostics, ServerInfo, SecretStores, Tasks, Mcp, Keybindings, Cleanup, SettingsFile, Fonts, GitHub, Live, ModelChoices, ServerSettings } from "vanish-native";
import { client } from "../../shell/api";
import { fixtureSettings } from "./fixture";

const live = { Licenses, Archive, ProjectActions, ProjectDetails, ServerDiagnostics, ServerInfo, SecretStores, Tasks, Mcp, Keybindings, Cleanup, SettingsFile, Fonts, GitHub, ModelChoices };

export type SettingsData = typeof live;

let current: SettingsData | null = null;

/** Set before anything renders, by a test. */
export function provideSettings(data: SettingsData) {
  current = data;
}

export function settingsData(): SettingsData {
  if (current) return current;
  if (Live.fixtures()) {
    current = fixtureSettings();
    ServerSettings.sample(client().connections().map(({ server, connected }) => ({ server, settings: {}, away: !connected })));
  } else {
    current = live;
    ServerSettings.follow();
  }
  return current;
}

/** The servers' settings, once they are followed. */
export function serverSettings(): typeof ServerSettings {
  settingsData();
  return ServerSettings;
}
