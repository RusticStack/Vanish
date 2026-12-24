// The app on a real connection: `bash scripts/live-test.sh` starts the invented server of
// vanish-client and runs this file. A plain `nsh test` skips it.
import { expect, open, test, type OpenOptions } from "nsh/test";
import { Live } from "vanish-native";

const live = Live.fixtures() ? test.skip : test;
const start = (options: OpenOptions = {}) =>
  open("./App.tsx", {
    platform: "windows",
    width: 1280,
    height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true }) },
    ...options,
  });

live("threads arrive from the server and a rename goes there and back", async () => {
  const app = await start();
  await app.waitFor("role:button[Fix the login redirect 0]");
  await app.press("role:button[Fix the login redirect 0]");
  await app.waitFor("role:header[Fix the login redirect 0]");
  await app.keyboard.press("mod+k");
  await app.waitFor("label:Commands");
  await app.type("label:Commands", "rename thread");
  await app.keyboard.press("enter");
  await app.waitFor("role:dialog[Rename thread]");
  await app.clear("label:Thread name");
  await app.type("label:Thread name", "Sign in goes home");
  await app.keyboard.press("enter");
  await app.waitFor("role:header[Sign in goes home]");
  await app.waitFor("role:button[Sign in goes home]");
});

live("a rename the server refuses is taken back and said", async () => {
  const app = await start();
  await app.waitFor("role:button[Add rate limits to the API 1]");
  await app.press("role:button[Add rate limits to the API 1]");
  await app.keyboard.press("mod+k");
  await app.waitFor("label:Commands");
  await app.type("label:Commands", "rename thread");
  await app.keyboard.press("enter");
  await app.waitFor("role:dialog[Rename thread]");
  await app.clear("label:Thread name");
  await app.type("label:Thread name", "refuse me");
  await app.keyboard.press("enter");
  await app.waitFor("Could not rename the thread");
  await app.waitFor("role:header[Add rate limits to the API 1]");
  expect(app.shows("role:button[refuse me]")).toBe(false);
});

live("deleting the open thread takes its row away", async () => {
  const app = await start();
  await app.waitFor("role:button[Upgrade the build tools 2]");
  await app.press("role:button[Upgrade the build tools 2]");
  await app.keyboard.press("mod+k");
  await app.waitFor("label:Commands");
  await app.type("label:Commands", "delete thread");
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Delete]");
  await app.press("role:button[Delete]");
  await app.waitUntil(() => !app.shows("role:button[Upgrade the build tools 2]"));
  await app.waitFor("role:button[Investigate slow start 3]");
});
