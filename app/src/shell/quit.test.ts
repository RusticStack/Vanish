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
  await app.press("role:button[Keep running and quit]");
  await app.waitUntil(() => app.quit());
});

test("closing the window asks too", async () => {
  const app = await start();
  await app.waitFor("Refactor the event queue");
  await app.window("main").pressClose();
  await app.waitFor(question);
  await app.press("role:button[Stop and quit]");
  await app.waitUntil(() => app.quit());
});

test("with the answer in the settings nothing is asked", async () => {
  const app = await start({ agentsOnQuit: "keep" });
  await app.waitFor("Refactor the event queue");
  await app.window("main").pressClose();
  await app.waitUntil(() => app.quit());
});

test("a WSL distribution with work is named, and the servers without work end", async () => {
  const app = await start({}, "../fixtures/distributions-work.tsx");
  await app.waitFor("Refactor the event queue");
  await app.quitRequest();
  await app.waitFor("role:dialog[An agent is still working]");
  await app.waitFor("1 agent and 2 scheduled tasks need the server in Ubuntu. It can go on without the window. Open Vanish again to see what happened.");
  await app.press("role:button[Keep running and quit]");
  await app.waitUntil(() => app.quit());
  expect(Object.keys(app.storage()).filter((key) => key.startsWith("fixture.ended."))).toEqual(["fixture.ended.local", "fixture.ended.wsl-Debian"]);
});

test("a server that does not start is said, with a way to try again", async () => {
  const app = await start({}, "../fixtures/server-fails.tsx");
  await app.waitFor("Vanish could not start on this computer");
  await app.press("role:button[Try again]");
  await app.waitUntil(() => !app.shows("Vanish could not start on this computer"));
});
