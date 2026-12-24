// Whose settings the pages show, and the servers' settings behind the rows.
import { computed, effect, signal, untracked } from "nsh";
import { ServerSettings, type Setting, type SettingsScope } from "vanish-native";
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

/** Follows one server setting for the scope the page shows; null while no server told it. */
export function serverSetting(path: string) {
  const state = signal<Setting | null>(serverSettings().now(untracked(scope), path));
  effect(() => {
    // The listener goes with this run of the effect, when the scope changes.
    ServerSettings.onChange(scope(), path, state.set);
  });
  return state;
}

export const saveServer = (path: string, value: unknown) => ServerSettings.set(untracked(scope), path, value as never);
export const resetServer = (path: string) => ServerSettings.reset(untracked(scope), path);
