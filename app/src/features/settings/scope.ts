// Whose settings the pages show, and the servers' settings behind the rows.
import { computed, effect, linkedSignal, signal, untracked } from "nsh";
import { ServerSettings, type SettingsScope } from "vanish-native";
import { client, findProject } from "../../shell/api";
import { serverSettings } from "./source";

const chosen = signal<SettingsScope>({});

/** The choice, as far as its server and project still exist. */
export const scope = computed<SettingsScope>(() => {
  const { server, project } = chosen();
  if (!server || !client().connections().some((connection) => connection.server === server)) return {};
  return project && findProject(server, project) ? { server, project } : { server };
});

export const setScope = (next: SettingsScope) => chosen.set(next);

export const projectName = (at: SettingsScope) => (at.server && at.project ? findProject(at.server, at.project)?.title : undefined);

export const serverName = (server: string) =>
  client().connections().find((connection) => connection.server === server)?.label ?? "the server";

/** Its name in the middle of a sentence. */
export const serverInText = (server: string) => serverName(server).replace(/^This computer$/, "this computer");

/** Follows one server setting; null while no server told it. */
export function settingAt(at: () => SettingsScope, path: string) {
  const read = () => serverSettings().now(at(), path);
  const state = linkedSignal(read);
  // The listener goes with this run of the effect, when another place is chosen.
  effect(() => {
    ServerSettings.onChange(at(), path, () => state.set(untracked(read)));
  });
  return state;
}

/** Follows one server setting for the scope the page shows. */
export const serverSetting = (path: string) => settingAt(scope, path);

export const saveServer = (path: string, value: unknown) => ServerSettings.set(untracked(scope), path, value as never);
export const resetServer = (path: string) => ServerSettings.reset(untracked(scope), path);
