// The app with chats that tell the user something: a link to `vanish://thread/raise/<kind>` of
// the flaky test's chat raises it.
import { mount, UrlScheme } from "nsh";
import type { Alert } from "vanish-native";
import { provideClient } from "../shell/client";
import { fixtureClient, raiseAlert } from ".";

provideClient(fixtureClient());
const { Shell } = await import("../shell/Shell");
mount(Shell);

UrlScheme.on("open", ({ url }) => {
  const kind = /^test:\/\/raise\/(\w+)$/.exec(url)?.[1];
  if (kind) raiseAlert({ server: "local", thread: "flaky", title: "Fix the flaky upload test", kind: kind as Alert["kind"], text: "" });
});
