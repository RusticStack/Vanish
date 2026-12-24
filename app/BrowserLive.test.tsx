// The browser on a real connection: `node scripts/browser-live.mjs <vanish program> <shell> <empty
// folder>` serves invented pages, starts the server and runs this file. A plain `nsh test` skips it.
import { expect, open, test, type App } from "nsh/test";
import { Live } from "vanish-native";

const LONG = { timeout: 30_000 };
const SITE = "localhost:47632";
const SHOTS = "C:/Projects/Vanish-port-audit/shots/preview";
const live = (name: string, body: () => Promise<void>) => (Live.fixtures() ? test.skip : test)(name, body, 240_000);

const start = async () => {
  const app = await open("./App.tsx", { platform: "windows", width: 1440, height: 900, storage: { "vanish.settings": JSON.stringify({ introSeen: true, rightPanelWidth: 800 }) } });
  await app.waitFor("role:button[Look at the harbor]", LONG);
  await app.press("role:button[Look at the harbor]");
  await app.waitFor("role:header[Look at the harbor]", LONG);
  await app.keyboard.press("ctrl+shift+j");
  await app.waitFor("label:Address", LONG);
  return app;
};
const go = async (app: App, address: string, title: string) => {
  await app.clear("label:Address");
  await app.type("label:Address", address);
  await app.keyboard.press("enter");
  await app.waitFor(`role:tab[${title}]`, LONG);
  await app.waitFor("You have control", LONG);
};
/** The page's top left corner is the origin. */
const click = (app: App, x: number, y: number) =>
  app.touch([{ id: 1, actions: [{ type: "down", target: "label:Picture of the page", position: { x, y } }, { type: "up" }] }]);
const keys: Record<string, string> = { " ": "space" };
const type = async (app: App, text: string) => {
  for (const letter of text) await app.keyboard.press(keys[letter] ?? letter);
};
/** What a tab is called, which the page itself says. */
const called = (app: App, title: string) => app.waitFor(`role:tab[${title}]`, LONG);

live("a page is seen, clicked and typed into", async () => {
  const app = await start();
  const began = Date.now();
  await go(app, SITE, "Harbor");
  console.log(`first page: ${Date.now() - began} ms`);
  await app.screenshot(`${SHOTS}/live-page.png`);
  // The page has a link first, then its search field.
  await click(app, 400, 600);
  await app.keyboard.press("tab");
  await app.keyboard.press("tab");
  await type(app, "grain and salt");
  await app.keyboard.press("enter");
  await called(app, "Found grain and salt");
  await app.press("role:button[Back]");
  await called(app, "Harbor");
  await app.press("role:button[Forward]");
  await called(app, "Found grain and salt");
});

live("what the page asks is answered in the app", async () => {
  const app = await start();
  await go(app, SITE, "Harbor");
  await click(app, 400, 600);
  for (let i = 0; i < 4; i += 1) await app.keyboard.press("tab");
  await app.keyboard.press("space");
  await app.waitFor("Name the ship", LONG);
  await app.type("label:Dialog response", "Aurora");
  await app.press("role:button[OK]");
  await called(app, "Aurora");
});

live("two tabs, one floats when the panel closes, and closing ends them", async () => {
  const app = await start();
  await go(app, `${SITE}/orders`, "Orders");
  await app.screenshot(`${SHOTS}/live-orders.png`);
  await app.keyboard.press("ctrl+shift+j");
  await app.waitFor("role:region[Floating browser preview]", LONG);
  await app.screenshot(`${SHOTS}/live-player.png`);
  await app.press("role:button[Open in right panel]");
  await app.press("role:button[Close Orders]");
  await app.waitUntil(() => !app.shows("role:tab[Orders]"));
  expect(app.shows("role:region[Floating browser preview]")).toBe(false);
});

live("a page that moves is followed", async () => {
  const app = await start();
  await go(app, `${SITE}/moving`, "Moving");
  await app.screenshot(`${SHOTS}/live-moving-1.png`);
  await app.wait(300);
  await app.screenshot(`${SHOTS}/live-moving-2.png`);
});
