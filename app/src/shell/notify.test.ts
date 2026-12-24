import { expect, open, test } from "nsh/test";

const start = (settings: object) =>
  open("../fixtures/alerts.tsx", {
    platform: "windows",
    width: 1280,
    height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, ...settings }) },
  });

test("a chat that needs the user is said in the app, and one press goes there", async () => {
  const app = await start({ inAppNotificationsEnabled: true });
  await app.waitFor("Refactor the event queue");
  await app.openWithUrl("vanish://raise/approval");
  await app.waitFor("Approval needed");
  await app.press("role:button[Open thread]");
  await app.waitFor("role:header[Fix the flaky upload test]");
  await app.waitUntil(() => !app.shows("Approval needed"));
  // It is on screen now: nothing more to say.
  await app.openWithUrl("vanish://raise/finished");
  await app.wait(300);
  expect(app.shows("Thread completed")).toBe(false);
});

test("what was answered elsewhere is taken down", async () => {
  const app = await start({ inAppNotificationsEnabled: true });
  await app.waitFor("Refactor the event queue");
  await app.openWithUrl("vanish://raise/question");
  await app.waitFor("Input needed");
  await app.openWithUrl("vanish://raise/cleared");
  await app.waitUntil(() => !app.shows("Input needed"));
});

test("without the settings nothing is said", async () => {
  const app = await start({});
  await app.waitFor("Refactor the event queue");
  await app.openWithUrl("vanish://raise/failed");
  await app.wait(300);
  expect(app.shows("Thread failed")).toBe(false);
});
