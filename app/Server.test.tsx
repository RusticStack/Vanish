// The app with the real server: `bash scripts/server-test.sh` makes a data folder with one chat
// and runs this file. A plain `nsh test` skips it.
import { expect, open, test, type OpenOptions } from "nsh/test";
import { Live, LocalServer } from "vanish-native";

const real = Live.fixtures() ? test.skip : test;
const start = (options: OpenOptions = {}) =>
  open("./App.tsx", {
    platform: "windows",
    width: 1280,
    height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, agentsOnQuit: "stop" }) },
    ...options,
  });

real(
  "the app starts its server, and a message gets its answer",
  async () => {
    const app = await start();
    await app.waitFor("role:button[Good morning]");
    await app.waitUntil(() => LocalServer.now().state === "running");
    await app.press("role:button[Good morning]");
    await app.waitFor("role:header[Good morning]");
    await app.waitFor("You wrote: Good morning");
    await app.type("id:message", "How are the tests?");
    await app.keyboard.press("enter");
    await app.waitFor("You wrote: How are the tests?");
    expect(LocalServer.now().error ?? null).toBe(null);
  },
  120_000,
);
