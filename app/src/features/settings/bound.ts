// One setting with everything its row needs, wherever it is kept.
import { deviceDefaults, setSetting, setting, type DeviceSettings } from "../../shell/api";
import type { Setting } from "vanish-native";
import type { Entry } from "./catalogue/types";
import { resetServer, saveServer, scope, serverSetting } from "./scope";

export interface Bound {
  value(): unknown;
  /** It differs from what holds without the user; `reset` puts that back. */
  changed(): boolean;
  set(value: unknown): void;
  reset(): void;
  /** Cannot be changed here and now. */
  locked(): boolean;
  /** What a server says about it; null for a setting of this device or while no server told it. */
  server(): Setting | null;
  readonly kept: "device" | "server" | "row";
}

const nothing: Bound = {
  value: () => undefined,
  changed: () => false,
  set: () => {},
  reset: () => {},
  locked: () => false,
  server: () => null,
  kept: "row",
};

function deviceBound(key: keyof DeviceSettings): Bound {
  return {
    ...nothing,
    value: () => setting(key),
    changed: () => setting(key) !== deviceDefaults[key],
    set: (value) => setSetting(key, value as never),
    reset: () => setSetting(key, deviceDefaults[key]),
    kept: "device",
  };
}

export function serverBound(path: string): Bound {
  const state = serverSetting(path);
  return {
    value: () => state()?.value ?? null,
    changed: () => {
      const source = state()?.source;
      return scope().project ? source === "project" : source === "server";
    },
    set: (value) => saveServer(path, value),
    reset: () => resetServer(path),
    locked: () => state() === null || state()!.serverOnly,
    server: state,
    kept: "server",
  };
}

/** Call it while a component renders. */
export function bind(entry: Entry): Bound {
  if (entry.device) return deviceBound(entry.device);
  if (entry.server) return serverBound(entry.server);
  return nothing;
}
