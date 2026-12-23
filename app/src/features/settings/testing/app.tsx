// The app as it is, on the invented state a test names as JSON in the storage under "scenario".
import "../../../ui/fonts";
import { mount, signal, Storage } from "nsh";
import { fixtureClient } from "../../../fixtures";
import { provideClient } from "../../../shell/client";
import { Shell } from "../../../shell/Shell";
import { fixtureAccounts } from "../accounts/fixture";
import { provideAccounts } from "../accounts/source";
import { fixtureConnections } from "../connections/fixture";
import { provideConnections } from "../connections/source";
import { fixtureOrca } from "../orca/fixture";
import { provideOrca } from "../orca/source";
import type { Scenario } from "./scenario";

function App() {
  const ready = signal(false);
  void Storage.getItem("scenario").then((text) => {
    const scenario = JSON.parse(text ?? "{}") as Scenario;
    const client = fixtureClient();
    provideClient(scenario.projects === false ? { ...client, projects: () => [] } : client);
    provideAccounts(fixtureAccounts(scenario.accounts));
    provideConnections(fixtureConnections(scenario.connections));
    provideOrca(fixtureOrca(scenario.orca));
    ready.set(true);
  });
  return <>{ready() ? <Shell /> : null}</>;
}

mount(App);
