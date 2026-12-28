import { expect, open, test } from "nsh/test";

const button = "role:button[Update Vanish on Workshop]";
const pressed = async () => {
  const app = await open("../fixtures/older-server.tsx", {
    platform: "windows",
    width: 1280,
    height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true }), "vanish.updates": JSON.stringify({ lookedAt: Date.now() }) },
  });
  await app.waitFor("Workshop runs another version of Vanish");
  await app.press(button);
  await app.waitFor("The new version is on its way there. It takes over as soon as no agent works.");
  return app;
};

test("an older server on another computer is updated with a press", async () => {
  const app = await pressed();
  await app.openWithUrl("vanish://server/updated");
  await app.waitUntil(() => !app.shows("Workshop runs another version of Vanish"));
});

test("why it keeps its version is said, and it can be tried again", async () => {
  const app = await pressed();
  await app.openWithUrl("vanish://server/refused");
  await app.waitFor("Version 1.0.0 does not work on Workshop, so version 0.0.9 stays there.");
  await app.waitFor("Version 0.0.9 is there. Something may not work until both have the same version.");
  expect(app.shows(button)).toBe(true);
});
