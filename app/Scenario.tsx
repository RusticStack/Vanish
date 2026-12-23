// For tests only: the app on the invented state a test names as JSON in the storage under "scenario".
// It lies beside nsh.json because NSH takes the folder of the opened file as the app, with its theme and assets.
import "./src/ui/fonts";
import { mount, signal, Storage } from "nsh";
import { fixtureClient } from "./src/fixtures";
import { provideClient } from "./src/shell/client";
import { Shell } from "./src/shell/Shell";
import { fixtureAccounts } from "./src/features/settings/accounts/fixture";
import { provideAccounts } from "./src/features/settings/accounts/source";
import { fixtureConnections } from "./src/features/settings/connections/fixture";
import { provideConnections } from "./src/features/settings/connections/source";
import { fixtureOrca } from "./src/features/settings/orca/fixture";
import { provideOrca } from "./src/features/settings/orca/source";
import type { Scenario } from "./src/features/settings/testing/scenario";

const client = fixtureClient();
const hasProjects = signal(true);
provideClient({ ...client, projects: () => (hasProjects() ? client.projects() : []) });

function App() {
  const ready = signal(false);
  void Storage.getItem("scenario").then((text) => {
    const scenario = JSON.parse(text ?? "{}") as Scenario;
    hasProjects.set(scenario.projects !== false);
    provideAccounts(fixtureAccounts(scenario.accounts));
    provideConnections(fixtureConnections(scenario.connections));
    provideOrca(fixtureOrca(scenario.orca));
    ready.set(true);
  });
  return <>{ready() ? <Shell /> : null}</>;
}

mount(App);
