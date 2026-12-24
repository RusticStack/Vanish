// Android devices on a real connection: `node scripts/device-live.mjs <vanish program> <Android SDK> <folder of
// virtual devices> <empty folder>` starts the server and runs this file. A plain `nsh test` skips it.
// The tests follow each other: the first starts the emulator, the last turns it off.
import { expect, open, test, type App } from "nsh/test";
import { Live } from "vanish-native";

const LONG = { timeout: 60_000 };
/** The first start of a virtual device, on a computer that builds something else. */
const START = { timeout: 300_000 };
const NAME = "Vanish Test";
const SCREEN = `label:Screen of ${NAME}`;
const CONTROLS = "role:toolbar[Device controls]";
/** Only the real program draws: with --target windows --headless. */
const picture = (app: App, name: string) => app.screenshot(`.nsh/test/${name}.png`).catch(() => undefined);
// Without a target only Linux hears keys in a view of its own; under one it is the program's own system.
let platform: "linux" | "windows" = "linux";
const real = (() => {
  try {
    return Live.fixtures() ? test.skip : test;
  } catch {
    // Under --target only the app has the module, and only the script runs this file that way.
    platform = "windows";
    return test;
  }
})();
const live = (name: string, body: () => Promise<void>) => real(name, body, 420_000);
const gone = (app: App, what: string) => app.waitUntil(() => !app.shows(what), LONG);

const start = async () => {
  const app = await open("./App.tsx", { platform, width: 1440, height: 900, storage: { "vanish.settings": JSON.stringify({ introSeen: true, rightPanelWidth: 800 }) } });
  await app.waitFor("role:button[Look at the harbor]", LONG);
  await app.press("role:button[Look at the harbor]");
  await app.waitFor("role:header[Look at the harbor]", LONG);
  await app.press("label:Toggle right panel");
  return app;
};
/** The picture of the device is there and moves with it. */
const drawn = async (app: App) => {
  await app.waitFor(CONTROLS, LONG);
  const began = Date.now();
  await app.waitUntil(() => app.enabled("role:button[Home]") && !app.shows(`label:Connecting to ${NAME}`), LONG);
  console.log(`its screen after ${Date.now() - began} ms`);
};
/** The device, which the chat still shows from the test before. */
const device = async () => {
  const app = await start();
  await app.waitFor(`role:tab[${NAME}]`, LONG);
  await app.press(`role:tab[${NAME}]`);
  await drawn(app);
  return app;
};
const tools = async (app: App) => {
  await app.press("role:button[Device tools]");
  await app.waitFor("role:switch[Reduce motion]", LONG);
};
const launch = async (app: App, name: string) => {
  await app.type("label:Start an app by its package", name);
  await app.keyboard.press("enter");
  await app.waitFor(`role:button[Stop ${name}]`, LONG);
};
/** What stands on the screen now, as "TextView: Settings". */
const elements = async (app: App) => {
  await app.press(app.shows("role:button[Read again]") ? "role:button[Read again]" : "role:switch[Show elements]");
  await app.waitUntil(() => app.shows("role:button[Read again]") && !app.shows("Reading the screen…"), LONG);
  return (app.accessibility("label:Elements of the screen")?.children ?? []).map((node) => node.name);
};
const element = async (app: App, wanted: RegExp) => {
  let last: readonly string[] = [];
  for (let i = 0; i < 20; i += 1) {
    last = await elements(app);
    const found = last.find((name) => wanted.test(name));
    if (found) return found;
    await app.wait(500);
  }
  throw new Error(`Nothing like ${wanted} among ${last.join(" | ")}`);
};
/** The boxes over the picture take the finger. */
const bare = async (app: App) => {
  await app.press("role:switch[Show elements]");
  await gone(app, "label:Elements of the screen");
};
/** Notches of the wheel, one after the other as a hand turns it; a device that is busy may miss one. */
const scroll = async (app: App, notches: number) => {
  for (let i = 0; i < Math.abs(notches); i += 1) {
    await app.wheel(SCREEN, { y: Math.sign(notches) * 120 });
    await app.wait(300);
  }
  await app.wait(1500);
};
const keys: Record<string, string> = { " ": "space" };
const type = async (app: App, text: string) => {
  for (const letter of text) await app.keyboard.press(keys[letter] ?? letter);
};
const isWide = (app: App) => {
  const { width, height } = app.layout(SCREEN)!;
  return width > height;
};
const turn = async (app: App, how: string, wide: boolean) => {
  await app.press("role:button[Turn the device]");
  await app.waitFor(`role:menuitem[${how}]`, LONG);
  await app.press(`role:menuitem[${how}]`);
  // waitUntil looks when something is drawn, which can be before the new layout.
  for (let i = 0; i < 120 && isWide(app) !== wide; i += 1) await app.wait(500);
  expect(isWide(app)).toBe(wide);
};

live("devices are turned on, and an emulator starts beside the chat", async () => {
  const app = await start();
  await app.press("role:button[Device]");
  await app.press("role:button[Turn on devices]");
  await app.waitFor(`role:button[Start ${NAME}]`, LONG);
  await picture(app, "live-device-list");
  const began = Date.now();
  await app.press(`role:button[Start ${NAME}]`);
  await app.waitFor("This can take a minute.", LONG);
  await picture(app, "live-device-starting");
  await app.waitFor(CONTROLS, START);
  console.log(`started after ${Date.now() - began} ms`);
  await drawn(app);
  await app.wait(1000);
  await picture(app, "live-device-home");
});

live("a finger, the wheel and the keyboard reach the device", async () => {
  const app = await device();
  await tools(app);
  await launch(app, "com.android.settings");
  await element(app, /: Settings$/);
  await picture(app, "live-device-elements");
  const before = await elements(app);
  await bare(app);
  await scroll(app, 4);
  expect(await elements(app)).not.toEqual(before);
  await bare(app);
  await scroll(app, -12);
  await element(app, /: Settings$/);
  await bare(app);
  // A test's finger lands in the middle, here on the entry "Apps".
  await app.drag(SCREEN, { x: 0, y: 0 });
  await element(app, /: Default apps$/);
  await bare(app);
  await app.press("role:button[Back]");
  await element(app, /: Settings$/);
  await bare(app);
  // It gives the keyboard to the device and moves nothing: the list is at its top.
  await app.drag(SCREEN, { x: 0, y: 200 });
  await app.wait(1500);
  for (const key of ["up", "up", "up", "up", "up", "down", "enter"]) {
    await app.keyboard.press(key);
    await app.wait(300);
  }
  await element(app, /^EditText/);
  await bare(app);
  await app.drag(SCREEN, { x: 0, y: 0 });
  await type(app, "sound 7");
  await element(app, /^EditText: sound 7$/);
  await picture(app, "live-device-typed");
  await bare(app);
  // The search is an app of its own over the settings, and would come back with them.
  for (let i = 0; i < 4; i += 1) {
    await app.press("role:button[Back]");
    await app.wait(1500);
    const back = (await elements(app)).some((name) => /: Settings$/.test(name));
    await bare(app);
    if (back) break;
  }
  await app.press("role:button[Home]");
  await app.press("role:button[Read the device again]");
  await gone(app, "role:button[Stop com.android.settings]");
});

live("the screen turns, and settings, place and permissions change", async () => {
  const app = await device();
  await tools(app);
  await launch(app, "com.android.settings");
  expect(isWide(app)).toBe(false);
  await turn(app, "Turned left", true);
  await element(app, /: Settings$/);
  await picture(app, "live-device-turned");
  await turn(app, "Upright", false);
  const dark = () => app.accessibility("role:switch[Dark mode]")?.checked;
  const light = dark();
  await app.press("role:switch[Dark mode]");
  await app.waitUntil(() => dark() !== light, LONG);
  await app.wait(5000);
  await picture(app, "live-device-dark");
  await app.press("role:switch[Dark mode]");
  await app.waitUntil(() => dark() === light, LONG);
  await app.type("label:Set the location", "59.3293, 18.0686");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.value("label:Set the location") === "", LONG);
  // It does not ask for the camera by itself, which would put the question in front.
  await launch(app, "com.android.chrome");
  await app.press("role:button[Allow Camera]");
  await app.waitFor("Allowed", LONG);
  await app.press("role:button[Revoke Camera]");
  // Android ends an app that loses a permission, so another one may be in front already.
  await app.waitUntil(() => app.shows("Revoked") || !app.shows("role:button[Stop com.android.chrome]"), LONG);
  await app.press("role:button[Home]");
});

live("its picture goes into the message, it floats without the panel, and it is turned off", async () => {
  const app = await device();
  await app.press("role:button[Add a screenshot to the message]");
  await app.waitFor(`${NAME}.jpg`, LONG);
  await app.keyboard.press("ctrl+alt+b");
  await app.waitFor("role:region[Floating device preview]", LONG);
  await app.waitUntil(() => !app.shows(`label:Connecting to ${NAME}`), LONG);
  await app.wait(1000);
  await picture(app, "live-device-floating");
  // The notice of the screenshot lies over the buttons for a moment.
  await gone(app, `Screenshot of ${NAME} added to the message`);
  await app.press("role:button[Open in right panel]");
  await app.waitFor("role:button[More about the device]", LONG);
  await drawn(app);
  await app.press("role:button[More about the device]");
  await app.waitFor(`role:menuitem[Turn off ${NAME}…]`, LONG);
  await app.press(`role:menuitem[Turn off ${NAME}…]`);
  await app.waitFor("role:button[Turn off]", LONG);
  await app.press("role:button[Turn off]");
  await gone(app, CONTROLS);
  await gone(app, `role:tab[${NAME}]`);
  await picture(app, "live-device-off");
});
