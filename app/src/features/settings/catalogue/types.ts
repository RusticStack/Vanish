// What the settings pages show, as data: the pages draw it and the search looks through it.
import type { DeviceSettings, SettingsPage } from "../../../shell/api";

export interface Choice {
  value: string | number | boolean | null;
  label: string;
  /** A second line in the list. */
  description?: string;
}

type Look =
  /** `on` and `off` for a setting that is no plain yes or no. */
  | { kind: "switch"; on?: unknown; off?: unknown }
  | { kind: "choice"; choices: readonly Choice[] }
  | { kind: "slider"; min: number; max: number; step: number; unit: string }
  /** After so many days, or never (null). `start` is what the switch turns on. */
  | { kind: "days"; min: number; max: number; start: number }
  | { kind: "number"; min: number; max: number; unit: string }
  | { kind: "text"; placeholder: string; lines?: boolean }
  /** The page draws it. */
  | { kind: "custom" };

/** Where it is kept: on this device, by the server (a path of its settings), or by the row itself. */
type Kept = { device: keyof DeviceSettings; server?: undefined } | { server: string; device?: undefined } | { device?: undefined; server?: undefined };

export type Entry = {
  /** Stable: a link and the search lead to it. */
  id: string;
  title: string;
  /** One plain sentence that says what it changes. */
  description: string | (() => string);
  /** More words the search finds it by. */
  terms?: string;
  /** Folded away under "Advanced" at the end of its section. */
  advanced?: boolean;
} & Look &
  Kept;

export interface Section {
  title: string;
  description?: string;
  entries: readonly Entry[];
}

export interface PageCatalogue {
  page: SettingsPage;
  sections: readonly Section[];
}

/** `Entry` with the literal types of its values checked. */
export const page = (page: SettingsPage, sections: readonly Section[]): PageCatalogue => ({ page, sections });
