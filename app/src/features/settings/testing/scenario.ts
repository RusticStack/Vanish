import { open, type OpenOptions } from "nsh/test";
import type { SettingsPage } from "../../../shell/api";
import type { SnapShotScenario } from "../../../shell/snapshots-fixture";
import type { AccountsScenario } from "../accounts/fixture";
import type { ConnectionsScenario } from "../connections/fixture";
import type { OrcaScenario } from "../orca/fixture";
import type { SettingsScenario } from "../fixture";

export interface Scenario {
  accounts?: AccountsScenario;
  connections?: ConnectionsScenario;
  orca?: OrcaScenario;
  settings?: SettingsScenario;
  snapShots?: SnapShotScenario;
  /** False: no project yet. */
  projects?: false;
  /** Opened at once: a real window cannot be given a link in a test. */
  page?: SettingsPage;
  /** The steps after the first intro are still open. */
  firstRun?: true;
}

export const start = (scenario: Scenario = {}, options: OpenOptions = {}) =>
  open("../../../../Scenario.tsx", {
    platform: "windows",
    width: 1280,
    height: 800,
    storage: { scenario: JSON.stringify(scenario), "vanish.settings": JSON.stringify({ introSeen: true, firstRunPending: scenario.firstRun ?? false }) },
    ...options,
  });

/** The app on one of the settings pages. */
export async function page(name: string, scenario: Scenario = {}, options: OpenOptions = {}) {
  const app = await start(scenario, options);
  await app.waitFor("role:navigation[Sidebar]");
  await app.openWithUrl(`vanish://settings/${name}`);
  return app;
}
