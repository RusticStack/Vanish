import { expect, open, test, type App } from "nsh/test";
import { fitted } from "./screen";
import { placeOf } from "./tools";

const SHOTS = "C:/Projects/Vanish-port-audit/shots/device";
const start = async (settings: object = {}) => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1440, height: 900, storage: { "vanish.settings": JSON.stringify({ introSeen: true, ...settings }) } });
  await app.press("role:button[Refactor the event queue]");
  return app;
};
const gone = (app: App, what: string) => app.waitUntil(() => !app.shows(what));
/** The panel with all devices, after they were turned on. */
const devices = async (settings?: object) => {
  const app = await start(settings);
  await app.press("label:Toggle right panel");
  await app.press("role:button[Device]");
  await app.press("role:button[Turn on devices]");
  await app.waitFor("Emulators");
  return app;
};
/** The Pixel in the panel. */
const pixel = async (settings?: object) => {
  const app = await devices(settings);
  await app.press("role:button[Open Pixel 9]");
  await app.waitFor("role:toolbar[Device controls]");
  return app;
};
/** Some addresses do something else to the invented devices. */
const visit = async (app: App, address: string) => {
  if (!app.shows("role:region[Device tools]")) await app.press("role:button[Device tools]");
  await app.waitFor("com.example.harbor");
  await app.type("label:Open a link on the device", address);
  await app.keyboard.press("enter");
};

test("a screen keeps its shape, and a place is two numbers on the earth", () => {
  expect(fitted(9 / 20, { width: 500, height: 600 })).toEqual({ width: 270, height: 600 });
  expect(fitted(20 / 9, { width: 500, height: 600 })).toEqual({ width: 500, height: 225 });
  expect(placeOf("52.52, 13.405")).toEqual({ latitude: 52.52, longitude: 13.405 });
  for (const wrong of ["", "52.52", "52.52,", "91, 0", "0, 181", "a, b", "1, 2, 3"]) expect(placeOf(wrong)).toBe(null);
});

test("devices are off until they are turned on, and then listed with what they need", async () => {
  const app = await start();
  await app.press("label:Toggle right panel");
  await app.press("role:button[Device]");
  await app.waitFor("Android devices beside your chats");
  await app.screenshot(`${SHOTS}/turn-on.png`);
  await app.press("role:switch[Agents can use devices]");
  await app.press("role:button[Turn on devices]");
  await app.waitFor("Galaxy S24");
  await app.waitFor("Unlock the phone and confirm “Allow USB debugging”. Its screen then shows by itself.");
  await app.screenshot(`${SHOTS}/list.png`);
});

test("a device that is off starts in a tab; closing the tab leaves it on, and it comes back", async () => {
  const app = await devices();
  await app.press("role:button[Start Tablet]");
  await app.waitFor("role:toolbar[Device controls]");
  await app.waitFor("label:Screen of Tablet");
  await app.press("role:button[Close Tablet]");
  await gone(app, "role:toolbar[Device controls]");
  await app.press("label:Toggle right panel");
  await app.press("role:button[Device]");
  await app.waitFor("role:button[Open Tablet]");
  await app.press("role:button[Turn off Tablet]");
  await app.press("role:button[Turn off]");
  await app.waitFor("role:button[Start Tablet]");
});

test("the tools show and change how the device is", async () => {
  const app = await pixel();
  await app.screenshot(`${SHOTS}/screen.png`);
  await app.press("role:button[Device tools]");
  await app.waitFor("com.example.harbor");
  await app.press("role:switch[Dark mode]");
  await app.waitFor("role:switch[Dark mode]");
  await app.press("role:switch[Show elements]");
  await app.waitFor("role:button[TextView: Berth 1]");
  await app.press("role:button[TextView: Berth 1]");
  await app.waitFor("berth_1");
  await app.screenshot(`${SHOTS}/tools.png`);
  await app.type("label:Set the location", "91, 13");
  await app.keyboard.press("enter");
  await app.waitFor("Enter two numbers, such as 52.52, 13.405.");
  await app.press("role:button[Revoke Camera]");
  await app.waitFor("Revoked");
  await app.press("role:button[Close device tools]");
  await gone(app, "role:button[TextView: Berth 1]");
});

test("a screenshot goes into the message", async () => {
  const app = await pixel();
  await app.press("role:button[Add a screenshot to the message]");
  await app.waitFor("Screenshot of Pixel 9 added to the message");
  await app.waitFor("Pixel 9.png");
});

test("a phone that did not allow the computer says what to do", async () => {
  const app = await devices();
  await app.press("role:button[2B031JEGR04, Not allowed yet]");
  await app.waitFor("2B031JEGR04 asks you first");
  await app.screenshot(`${SHOTS}/unauthorized.png`);
});

test("a device floats when the panel closes, and there is one of a kind over the chat", async () => {
  const app = await pixel();
  await app.keyboard.press("ctrl+alt+b");
  await app.waitFor("role:region[Floating device preview]");
  await app.screenshot(`${SHOTS}/floating.png`);
  await app.press("role:button[Open in right panel]");
  await gone(app, "role:region[Floating device preview]");
  await app.press("role:button[More about the device]");
  await app.press("role:menuitem[Float over chat]");
  await app.waitFor("role:region[Floating device preview]");
  await app.press("role:button[Close floating preview]");
  await gone(app, "role:region[Floating device preview]");
});

test("what an agent opens floats over the chat, or stands in the panel where the user wants that", async () => {
  const app = await pixel();
  await visit(app, "agent");
  await app.waitFor("role:region[Floating device preview]");
  const other = await pixel({ browserAutoShowFloatingPreview: false });
  await visit(other, "agent");
  await other.waitFor("label:Screen of Tablet");
  expect(other.shows("role:region[Floating device preview]")).toBe(false);
});

test("a computer without the SDK or without devices says how to get them", async () => {
  const app = await pixel();
  await visit(app, "broken");
  await app.press("role:button[More about the device]");
  await app.press("role:menuitem[All devices]");
  await app.waitFor("Could not read the devices.");
  await app.press("role:button[Details]");
  await app.waitFor("cannot connect to daemon");
  await app.screenshot(`${SHOTS}/broken.png`);
  const empty = await pixel();
  await visit(empty, "none");
  await empty.press("label:Toggle right panel");
  await empty.press("role:button[Device]");
  await empty.waitFor("No Android devices");
  const bare = await pixel();
  await visit(bare, "bare");
  await bare.press("label:Toggle right panel");
  await bare.press("role:button[Device]");
  await bare.waitFor("Android tools are missing");
  await bare.screenshot(`${SHOTS}/no-sdk.png`);
});

test("the settings say who may use devices and what the computer has", async () => {
  const app = await start();
  await app.press("role:button[Settings]");
  await app.press("role:button[Devices]");
  await app.press("role:switch[Use devices]");
  await app.press("role:switch[Agents can use devices]");
  await app.waitFor("/home/ada/Android/Sdk");
  await app.waitFor("2 emulators, 2 phones");
  await app.screenshot(`${SHOTS}/settings.png`);
});

test("a phone shows a device as a page of the chat", async () => {
  const app = await open("../../shell/phone/chat-app.tsx", { platform: "windows", width: 412, height: 915, safeArea: { top: 32, bottom: 24, left: 0, right: 0 }, storage: { "vanish.settings": JSON.stringify({ introSeen: true }) } });
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Refactor the event queue. Actions]");
  await app.press("role:menuitem[Devices]");
  await app.press("role:button[Turn on devices]");
  await app.waitFor("Emulators");
  await app.screenshot(`${SHOTS}/phone-list.png`);
  await app.press("role:button[Open Pixel 9]");
  await app.waitFor("role:toolbar[Device controls]");
  await app.waitFor("label:Screen of Pixel 9");
  await app.screenshot(`${SHOTS}/phone-screen.png`);
  await app.press("role:button[Device tools]");
  await app.waitFor("com.example.harbor");
  await app.screenshot(`${SHOTS}/phone-tools.png`);
  await app.press("label:Go back");
  await app.press("role:button[Devices]");
  await app.waitFor("role:toolbar[Device controls]");
});
