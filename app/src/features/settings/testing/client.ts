// Imported before the shell: parts of it read the client while they load.
import { signal } from "nsh";
import type { SampleServer } from "vanish-native";
import { fixtureClient } from "../../../fixtures";
import { provideClient } from "../../../shell/client";

const client = fixtureClient();
export const hasProjects = signal(true);
/** Servers in place of the one of the fixtures, the first of which has its projects. */
export const servers = signal<readonly SampleServer[] | null>(null);
provideClient({
  ...client,
  projects: () => (hasProjects() ? client.projects() : []),
  connections: () =>
    servers()?.map(({ server, away }) => ({ server, label: server === "local" ? "This computer" : server, connected: !away, text: away ? "Not connected" : "Connected", canUpdate: false })) ?? client.connections(),
});
