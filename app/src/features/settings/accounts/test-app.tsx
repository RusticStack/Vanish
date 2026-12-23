// The app as it is, on the invented state a test names in the storage under "scenario".
import "../../../ui/fonts";
import { mount, signal, Storage } from "nsh";
import { fixtureClient } from "../../../fixtures";
import { provideClient } from "../../../shell/client";
import { Shell } from "../../../shell/Shell";
import { fixtureAccounts, type AccountsScenario } from "./fixture";
import { provideAccounts } from "./source";

provideClient(fixtureClient());

function App() {
  const ready = signal(false);
  void Storage.getItem("scenario").then((scenario) => {
    provideAccounts(fixtureAccounts((scenario ?? "content") as AccountsScenario));
    ready.set(true);
  });
  return <>{ready() ? <Shell /> : null}</>;
}

mount(App);
