// The app with a second computer that runs an older Vanish. Its update ends when a link says so:
// `vanish://server/refused`, then `vanish://server/updated`.
import { mount, UrlScheme } from "nsh";
import { provideClient } from "../shell/client";
import { fixtureClient } from ".";

let updated = () => {};
let refused: (error: Error) => void = () => {};

const workshop = { server: "workshop", label: "Workshop", connected: true, text: "Connected", otherVersion: "0.0.9", canUpdate: true };
provideClient(
  fixtureClient({
    servers: [workshop],
    updateServer: () =>
      new Promise((resolve, reject) => {
        updated = resolve;
        refused = reject;
      }),
  }),
);
const { Shell } = await import("../shell/Shell");
mount(Shell);

UrlScheme.on("open", ({ url }) => {
  if (url === "vanish://server/updated") updated();
  if (url === "vanish://server/refused") refused(new Error("Version 1.0.0 does not work on Workshop, so version 0.0.9 stays there."));
});
