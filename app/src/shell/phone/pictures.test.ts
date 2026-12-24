// Pictures of the phone's screens in a window as large as one. They need `--target`.
import { open, test, type App, type OpenOptions } from "nsh/test";

const SLOW = 180_000;
const SHOTS = "C:/Projects/Vanish-port-audit/shots/android";
const settings = (more: object = {}) => ({ "vanish.settings": JSON.stringify({ introSeen: true, ...more }) });
const size = { width: 412, height: 915, safeArea: { top: 32, bottom: 24, left: 0, right: 0 } };
const start = (entry = "./sample-app.tsx", options: OpenOptions = {}) => open(entry, { platform: "windows", ...size, storage: settings(), ...options });
const shot = (app: App, name: string) => app.screenshot(`${SHOTS}/${name}.png`);

test("the first start", async () => {
  const app = await start("../../../Phone.tsx");
  await app.waitFor("Which computer runs your agents?");
  await shot(app, "welcome");
  for (const host of ["offline", "untailed", "nowhere", "example.com", "asleep", "empty", "router", "?"]) {
    await app.type("role:textbox[Computer]", host);
    await app.press(app.shows("Try again") ? "Try again" : "Connect");
    await app.waitFor("Try again");
    await shot(app, `welcome-${host === "?" ? "wrong" : host}`);
  }
  await app.type("role:textbox[Computer]", "studio-pc");
  await app.press("Connect");
  await app.waitFor("Turn on notifications");
  await shot(app, "welcome-notices");
}, SLOW);

test("the list, a chat and a new one", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await shot(app, "chats");
  await app.press("label:Search chats");
  await app.waitFor("role:textbox[Search chats]");
  await shot(app, "chats-search");
  await app.press("label:Go back");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  await shot(app, "chat");
  await app.press("label:Branch, changes and scripts");
  await shot(app, "chat-about");
}, SLOW);

test("the tabs", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.press("role:tab[Usage]");
  await shot(app, "usage");
  await app.press("role:tab[Settings]");
  await app.waitFor("Environments");
  await shot(app, "settings");
  await app.press("Environments");
  await app.waitFor("Studio PC");
  await shot(app, "computers");
}, SLOW);

test("a new chat", async () => {
  const app = await start();
  await app.press("label:New chat");
  await app.waitFor("What should we build in");
  await shot(app, "new-chat");
}, SLOW);
