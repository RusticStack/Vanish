// For tests only: the app on the invented state a test names as JSON in the storage under "scenario".
// It lies beside nsh.json because NSH takes the folder of the opened file as the app, with its theme and assets.
import "./src/ui/fonts";
import { mount, signal, Storage } from "nsh";
import { ServerSettings } from "vanish-native";
import { hasProjects, servers } from "./src/features/settings/testing/client";
import { Shell } from "./src/shell/Shell";
import { navigate } from "./src/shell/navigation";
import { provideSnapShots } from "./src/shell/snapshots";
import { invented } from "./src/shell/snapshots-fixture";
import { fixtureAccounts } from "./src/features/settings/accounts/fixture";
import { provideAccounts } from "./src/features/settings/accounts/source";
import { fixtureConnections } from "./src/features/settings/connections/fixture";
import { provideConnections } from "./src/features/settings/connections/source";
import { fixtureOrca } from "./src/features/settings/orca/fixture";
import { provideOrca } from "./src/features/settings/orca/source";
import { fixtureSettings } from "./src/features/settings/fixture";
import { provideSettings } from "./src/features/settings/source";
import type { Scenario } from "./src/features/settings/testing/scenario";

function App() {
  const ready = signal(false);
  void Storage.getItem("scenario").then((text) => {
    const scenario = JSON.parse(text ?? "{}") as Scenario;
    hasProjects.set(scenario.projects !== false);
    provideAccounts(fixtureAccounts(scenario.accounts));
    provideConnections(fixtureConnections(scenario.connections));
    provideOrca(fixtureOrca(scenario.orca));
    provideSettings(fixtureSettings(scenario.settings));
    provideSnapShots(invented(scenario.snapShots));
    const samples = scenario.settings?.servers ?? [{ server: "local", settings: {}, away: false }];
    servers.set(samples);
    ServerSettings.sample(samples);
    if (scenario.page) navigate({ name: "settings", page: scenario.page });
    ready.set(true);
  });
  return <>{ready() ? <Shell /> : null}</>;
}

mount(App);
