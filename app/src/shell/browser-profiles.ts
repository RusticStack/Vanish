// The browser's profiles: two that are always there, and the user's own.
import type { BrowserProfileRow } from "vanish-native";
import { setting } from "./settings";

export const DEFAULT_PROFILE = "default";
export const INCOGNITO_PROFILE = "incognito";

/** Every profile a tab can be opened in. */
export const browserProfiles = (): readonly BrowserProfileRow[] => [
  { id: DEFAULT_PROFILE, name: "Default", incognito: false },
  { id: INCOGNITO_PROFILE, name: "Incognito", incognito: true },
  ...setting("browserProfiles").map(({ id, name }) => ({ id, name, incognito: false })),
];

/** The profile of new tabs. */
export const firstBrowserProfile = () => {
  const id = setting("browserDefaultProfileId");
  return id !== INCOGNITO_PROFILE && browserProfiles().some((profile) => profile.id === id) ? id : DEFAULT_PROFILE;
};

export const browserProfileName = (id: string) => browserProfiles().find((profile) => profile.id === id)?.name ?? "A removed profile";
