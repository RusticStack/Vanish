// The app with the real server: `bash scripts/server-test.sh` makes a data folder with one chat
// and runs this file. A plain `nsh test` skips it.
import { expect, open, test, type OpenOptions } from "nsh/test";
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

real(
  "release keeps the draft, and the next message resumes this chat once",
  async () => {
    const app = await start();
    const row = "role:button[Good morning]";
    const field = "id:message";
    const idle = "label:Finished · Session idle. Agent session details";
    const released = "label:Finished · Session released. Agent session details";
    await app.waitFor(row);
    await app.press(row);
    await app.waitFor("You wrote: Good morning");
    await app.type(field, "Ready to review?");
    await app.keyboard.press("enter");
    await app.waitFor("You wrote: Ready to review?");
    await app.waitFor(idle);
    await app.type(field, "Keep going");
    // Looking for another chat must not release the session still on screen.
    await app.keyboard.press("mod+l");
    await app.type("label:Search threads", "review");
    await app.waitFor(row);
    await app.keyboard.press("mod+shift+r");
    await app.keyboard.press("escape");
    await app.waitFor(row);
    await app.rightClick(row);
    await app.press("role:menuitem[Release session]");
    await app.waitFor(released);
    expect(app.value(field)).toBe("Keep going");
    await app.press("id:send");
    await app.waitFor("You wrote: Keep going");
    await app.waitFor(idle);
    expect(app.texts().filter((text) => text === "You wrote: Keep going").length).toBe(1);
    await app.keyboard.press("mod+shift+r");
    await app.waitFor(released);
    await app.waitFor("You wrote: Good morning");
  },
  120_000,
);
