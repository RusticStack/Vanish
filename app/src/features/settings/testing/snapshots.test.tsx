import { expect, test, type App } from "nsh/test";
import type { SnapShotScenario } from "../../../shell/snapshots-fixture";
import { refusal } from "../capture-keys";
import { page } from "./scenario";

const windows = [
  { app: "Paint", title: "harbor.png - Paint" },
  { app: "Notepad", title: "tides.txt - Notepad" },
];

async function snapShots(scenario: SnapShotScenario) {
  const app = await page("snapshots", { snapShots: { windows, ...scenario } });
  await app.press("role:switch[SnapShots]");
  return app;
}

const attached = (app: App) => app.waitFor("text:/^window-.*\\.png$/");

test("the shortcut puts the window in front into the message that was open before", async () => {
  const app = await snapShots({});
  await app.waitFor("Ready to capture");
  await app.keyboard.press("mod+shift+9");
  await attached(app);
  expect(app.shows("role:switch[SnapShots]")).toBe(false);
});

test("with Vanish in front one chooses the window, also from the command palette", async () => {
  const app = await snapShots({ ownInFront: true });
  await app.waitFor("Ready to capture");
  await app.keyboard.press("mod+shift+9");
  await app.waitFor("tides.txt - Notepad");
  await app.keyboard.press("escape");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "screenshot");
  await app.waitFor("Take a SnapShot of a window…");
  await app.keyboard.press("enter");
  await app.type("label:Commands", "tides");
  await app.keyboard.press("enter");
  await attached(app);
});

test("a shortcut that typing needs, that Vanish uses or that is taken says so", async () => {
  expect(refusal("mod+c", null)).toContain("Other apps use shortcuts like this one.");
  expect(refusal("shift+a", null)).toContain("Other apps use shortcuts like this one.");
  expect(refusal("mod+shift+o", "New thread")).toContain('Vanish already uses this for "New thread".');
  expect(refusal("mod+f8", null)).toBe(null);
  expect(refusal("mod+shift+8", null)).toBe(null);
  const app = await snapShots({ taken: ["mod+shift+9"] });
  await app.waitFor("text:/^This shortcut is already used by the system/");
  // The recorder itself hears keys only with --target windows.
  await app.press("label:Capture shortcut");
  await app.waitFor("Press your shortcut. Esc cancels.");
});

test("what goes wrong is said, and a desktop without a way to capture has no switch", async () => {
  const app = await snapShots({ problem: "That window is closed or minimized." });
  await app.waitFor("Ready to capture");
  await app.keyboard.press("mod+shift+9");
  await app.waitFor("SnapShot failed");
  const without = await page("snapshots", { snapShots: { way: "none" } });
  await without.waitFor("SnapShots need a desktop that lets apps take pictures");
  expect(without.shows("role:switch[SnapShots]")).toBe(false);
});
