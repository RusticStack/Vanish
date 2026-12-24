// The app with the real server: `bash scripts/server-test.sh` makes a data folder with one chat
// and runs this file. A plain `nsh test` skips it.
import { open, test, type OpenOptions } from "nsh/test";
import { Live } from "vanish-native";

const real = (() => {
  try {
    return Live.fixtures() ? test.skip : test;
  } catch {
    // Under --target only the app has the module, and only the script runs this file that way.
    return test;
  }
})();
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
    await app.press("role:button[Good morning]");
    await app.waitFor("role:header[Good morning]");
    await app.waitFor("You wrote: Good morning");
    await app.type("id:message", "How are the tests?");
    await app.keyboard.press("enter");
    await app.waitFor("You wrote: How are the tests?");
    // "Done" in the list means unread, and this chat is on screen.
    await app.waitUntil(() => !app.shows("Done"));
  },
  120_000,
);
