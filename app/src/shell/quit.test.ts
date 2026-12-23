import { expect, open, test } from "nsh/test";

const start = (settings: object = {}, entry = "../../App.tsx") =>
  open(entry, {
    platform: "windows",
    width: 1280,
    height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, ...settings }) },
  });

const question = "role:dialog[2 agents are still working]";

test("quitting while agents work asks, and can be taken back", async () => {
  const app = await start();
  await app.waitFor("Refactor the event queue");
  await app.quitRequest();
  await app.waitFor(question);
  await app.press("role:button[Cancel]");
  await app.waitUntil(() => !app.shows(question));
  expect(app.quit()).toBe(false);
  await app.quitRequest();
  await app.press("role:button[Let them work and quit]");
  await app.waitUntil(() => app.quit());
});

test("closing the window asks too", async () => {
  const app = await start();
  await app.waitFor("Refactor the event queue");
  await app.window("main").pressClose();
  await app.waitFor(question);
  await app.press("role:button[Stop them and quit]");
  await app.waitUntil(() => app.quit());
});

test("with the answer in the settings nothing is asked", async () => {
  const app = await start({ agentsOnQuit: "keep" });
  await app.waitFor("Refactor the event queue");
  await app.window("main").pressClose();
  await app.waitUntil(() => app.quit());
});

test("a server that does not start is said, with a way to try again", async () => {
  const app = await start({}, "../fixtures/server-fails.tsx");
  await app.waitFor("Vanish could not start on this computer");
  await app.press("role:button[Try again]");
  await app.waitUntil(() => !app.shows("Vanish could not start on this computer"));
});
