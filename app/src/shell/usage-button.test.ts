import { expect, open, test } from "nsh/test";

const start = (settings: object = {}, rings?: unknown) =>
  open("../../App.tsx", {
    platform: "windows", width: 1100, height: 780,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, ...settings }), ...(rings ? { "vanish.sample.rings": JSON.stringify(rings) } : {}) },
  });

test("the Usage button says how much is left of each vendor's limits, and opens the page", async () => {
  const app = await start();
  await app.waitFor("role:button[/^Usage\\. Codex\\. 5h: 18% left, resets .*\\. Week: 59% left, resets .*\\. Claude Work\\. 5h: 6% left/]");
  await app.press("role:button[/^Usage\\. Codex/]");
  await app.waitFor("role:header[Usage]");
});

test("the Usage button says what is used when the user wants that", async () => {
  const app = await start({ usageLimitsShowUsed: true });
  await app.waitFor("role:button[/^Usage\\. Codex\\. 5h: 82% used/]");
});

test("the Usage button stays as it was while no limits are known", async () => {
  const app = await start({}, []);
  await app.waitFor("role:button[Usage]");
  expect(app.shows("role:button[/Codex/]")).toBe(false);
});
