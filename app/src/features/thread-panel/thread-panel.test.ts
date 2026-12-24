import { open, test, type OpenOptions } from "nsh/test";
import { fixtureSettings } from "../settings/fixture";
import { provideSettings } from "../settings/source";

const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const start = (options: OpenOptions = {}) => open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: settled, ...options });

test("the script that ran last is the one to run again, and the action to add stands beside it", async () => {
  provideSettings(fixtureSettings());
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:button[Run Dev server]");
  await app.press("role:button[Script actions]");
  await app.press("role:menuitem[Tests]");
  await app.waitFor("role:button[Run Tests]");
  await app.press("role:button[Script actions]");
  await app.press("role:menuitem[Add project script]");
  await app.waitFor("role:dialog");
});

test("the limits open to their windows", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Claude limits]");
  await app.waitFor("5h");
});
