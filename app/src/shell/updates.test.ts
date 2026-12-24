import { expect, open, test } from "nsh/test";

const start = (storage: Record<string, string> = {}) =>
  open("../fixtures/update.tsx", {
    platform: "windows",
    width: 1280,
    height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true }), ...storage },
  });

const notice = "role:button[Vanish 1.1.0 is available]";

test("a new version waits for a press, and for the agents", async () => {
  const app = await start();
  await app.waitFor(notice);
  await app.press(notice);
  await app.waitFor("Chats of other computers open twice as fast");
  await app.press("role:button[Update]");
  await app.waitFor("Downloading the new version…");
  await app.openWithUrl("vanish://update/downloaded");
  await app.waitFor("Downloaded. Vanish starts again as soon as no agent on this computer works.");
  await app.press("role:button[Cancel the update]");
  await app.waitFor("role:button[Update]");
});

test("a failed download is said, and the notice can be put away", async () => {
  const app = await start();
  await app.waitFor(notice);
  await app.press(notice);
  await app.press("role:button[Update]");
  await app.waitFor("Downloading the new version…");
  await app.openWithUrl("vanish://update/refused");
  await app.waitFor("The connection dropped before this finished.");
  await app.press("role:button[Not now]");
  await app.waitUntil(() => !app.shows(notice));
});

test("nobody is asked twice a day", async () => {
  const app = await start({ "vanish.updates": JSON.stringify({ lookedAt: Date.now() }) });
  await app.waitFor("Refactor the event queue");
  expect(app.shows(notice)).toBe(false);
});

test("after an update the same chat is open", async () => {
  const leaving = { version: "1.0.0", route: { name: "chat", chat: { server: "local", thread: "docs" } }, windows: [] };
  const app = await start({ "vanish.updates": JSON.stringify({ lookedAt: Date.now(), leaving }) });
  await app.waitFor("Vanish is now version 1.0.0");
});
