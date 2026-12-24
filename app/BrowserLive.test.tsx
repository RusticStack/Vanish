// The browser on a real connection: `node scripts/browser-live.mjs <vanish program> <shell> <empty
// folder>` serves invented pages, starts the server and runs this file. A plain `nsh test` skips it.
import { expect, open, test, type App } from "nsh/test";
import { Live } from "vanish-native";

const LONG = { timeout: 30_000 };
const SITE = "localhost:47632";
/** Only the real program draws: with --target windows --headless. */
const picture = (app: App, name: string) => app.screenshot(`.nsh/test/${name}.png`).catch((error) => console.log(`no picture ${name}: ${error}`));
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
const live = (name: string, body: () => Promise<void>) => real(name, body, 240_000);

/** Words typed into the address bar are looked for on the invented site too: no test leaves this computer. */
const start = async () => {
  const app = await open("./App.tsx", { platform, width: 1440, height: 900, storage: { "vanish.settings": JSON.stringify({ introSeen: true, rightPanelWidth: 800, browserSearchEngine: "custom", browserCustomSearchUrl: `http://${SITE}/found?q=%s` }) } });
  await app.waitFor("role:button[Look at the harbor]", LONG);
  await app.press("role:button[Look at the harbor]");
  await app.waitFor("role:header[Look at the harbor]", LONG);
  await app.keyboard.press("ctrl+shift+j");
  await app.waitFor("label:Address", LONG);
  // The app of the test before may still have had the page when this one came.
  await app.waitUntil(() => app.shows("You have control") || app.shows("role:button[Take control]"), LONG);
  if (!app.shows("You have control")) await app.press("role:button[Take control]");
  await app.waitFor("You have control", LONG);
  return app;
};
const go = async (app: App, address: string, title: string) => {
  await app.clear("label:Address");
  await app.type("label:Address", address);
  await app.keyboard.press("enter");
  await app.waitFor(`role:tab[${title}]`, LONG);
  await app.waitFor("You have control", LONG);
};
const PAGE = "label:Picture of the page";
/** The mouse in the middle of the page, where the invented pages have nothing. */
const click = (app: App) => app.drag(PAGE, { x: 0, y: 0 });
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
  await picture(app, "live-page");
  // The page has a link first, then its search field.
  await click(app);
  await app.keyboard.press("tab");
  await app.keyboard.press("tab");
  await type(app, "grain and salt");
  await app.wait(500);
  await picture(app, "live-typed");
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
  await click(app);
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
  await app.wheel(PAGE, { y: 900 });
  await app.wait(500);
  await picture(app, "live-orders");
  await app.keyboard.press("ctrl+shift+j");
  await app.waitFor("role:region[Floating browser preview]", LONG);
  // The panel's viewer lets go of the page as it closes.
  await app.waitUntil(() => !app.shows("Another viewer has control"), LONG);
  await picture(app, "live-player");
  await app.press("role:button[Open in right panel]");
  await app.press("role:button[Close Orders]");
  await app.waitUntil(() => !app.shows("role:tab[Orders]"));
  expect(app.shows("role:region[Floating browser preview]")).toBe(false);
});

live("a text is found, and a picture and a video of the page are taken along", async () => {
  const app = await start();
  await go(app, `${SITE}/orders`, "Orders");
  await click(app);
  await app.keyboard.press("ctrl+f");
  await app.waitFor("label:Find", LONG);
  await app.type("label:Find", "order 15");
  await app.waitFor("1 of 11", LONG);
  await app.keyboard.press("shift+enter");
  await app.waitFor("11 of 11", LONG);
  await app.wait(500);
  await picture(app, "live-found");
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("label:Find"));
  await app.press("role:button[Add a picture of the page to the message]");
  await app.waitFor("browser-page.png", LONG);
  await app.press("label:Preview menu");
  await app.press("Record the page");
  await app.waitFor("role:button[Stop recording]", LONG);
  await app.wheel(PAGE, { y: 900 });
  await app.wait(1000);
  await picture(app, "live-recording");
  await app.press("role:button[Stop recording]");
  // The browser says which kind of video it can make.
  await app.waitUntil(() => app.shows("Downloaded recording.mp4") || app.shows("Downloaded recording.webm"), LONG);
});

live("a right click on a link opens it in a tab of its own", async () => {
  const app = await start();
  await go(app, `${SITE}/quay`, "Quay");
  await app.rightClick(PAGE);
  await app.waitFor("Open link in new tab", LONG);
  await picture(app, "live-menu");
  await app.press("Open link in new tab");
  await called(app, "Orders");
  expect(app.shows("role:tab[Quay]")).toBe(true);
});

live("what was opened in a chat while another was on screen floats on return", async () => {
  const app = await start();
  await go(app, `${SITE}/later`, "Later");
  await app.press("role:button[Look at the crews]");
  await app.waitFor("role:header[Look at the crews]", LONG);
  await app.wait(5000);
  await app.press("role:button[Look at the harbor]");
  await app.waitFor("role:region[Floating browser preview]", LONG);
  await picture(app, "live-returned");
});

live("a chat opened for the first time floats what came since the app runs, and nothing older", async () => {
  const app = await start();
  await go(app, `${SITE}/beside`, "Beside");
  await app.wait(5000);
  await app.press("role:button[Count the crates]");
  await app.waitFor("role:header[Count the crates]", LONG);
  await app.wait(3000);
  expect(app.shows("role:region[Floating browser preview]")).toBe(false);
  await app.press("role:button[Mend the nets]");
  await app.waitFor("role:region[Floating browser preview]", LONG);
  await picture(app, "live-first-look");
});

live("what a page logs is read, as it comes, and cleared", async () => {
  const app = await start();
  await go(app, `${SITE}/talks`, "Talks");
  await app.press("label:Preview menu");
  await app.press("Show console");
  await app.waitFor("Ships 3", LONG);
  await app.waitFor("Berth 2 has no crane", LONG);
  await click(app);
  await app.waitUntil(() => app.texts().some((text) => text.startsWith("Uncaught Error: Sunk")), LONG);
  await picture(app, "live-console");
  await app.press("role:button[Clear]");
  await app.waitFor("The page has logged nothing.");
  await click(app);
  await app.waitUntil(() => app.texts().some((text) => text.startsWith("Uncaught Error: Sunk")), LONG);
  expect(app.shows("Ships 3")).toBe(false);
});

live("a page of the project is shown as a file of the server", async () => {
  const app = await start();
  await app.keyboard.press("ctrl+p");
  await app.waitFor("role:dialog[File picker]");
  await app.type("role:dialog[File picker]", "berths.html");
  await app.waitFor("role:option[berths.html]", LONG);
  await app.waitUntil(() => !app.shows("label:Searching"), LONG);
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Open file in preview browser]", LONG);
  await app.press("role:button[Open file in preview browser]");
  await called(app, "Berths");
  await picture(app, "live-file");
});

live("a page that moves is followed", async () => {
  const app = await start();
  await go(app, `${SITE}/moving`, "Moving");
  await picture(app, "live-moving-1");
  await app.wait(300);
  await picture(app, "live-moving-2");
});
