import { expect, open, test, type OpenOptions } from "nsh/test";
import { placed, resized, sized } from "../../shell/float";
import { problem } from "./problems";
import { drawn } from "./sizes";

const SHOTS = ".nsh/test";
const start = (settings: object = {}, options: OpenOptions = {}) =>
  open("../../../App.tsx", { platform: "windows", width: 1440, height: 900, storage: { "vanish.settings": JSON.stringify({ introSeen: true, ...settings }) }, ...options });
type App = Awaited<ReturnType<typeof start>>;

const gone = (app: App, what: string) => app.waitUntil(() => !app.shows(what));
/** A chat with a new tab in the panel. */
const browsing = async (settings?: object) => {
  const app = await start(settings);
  await app.press("role:button[Refactor the event queue]");
  await app.keyboard.press("ctrl+shift+j");
  await app.waitFor("label:Address");
  return app;
};
const go = async (app: App, address: string) => {
  await app.clear("label:Address");
  await app.type("label:Address", address);
  await app.keyboard.press("enter");
};

test("the player keeps the page's shape and stays in the chat", () => {
  const room = { width: 800, height: 600 };
  const first = placed({ width: null, at: null }, 1.6, room);
  expect(first).toEqual({ width: 320, height: 260, x: 468, y: 12 });
  expect(sized(5000, 1.6, room)).toEqual({ width: 776, height: 545 });
  expect(sized(1, 1.6, room).width).toBe(240);
  // The corner that is dragged moves; the opposite one stays.
  const larger = resized(first, "sw", { x: -160, y: 100 }, 1.6, room);
  expect(larger.x + larger.width).toBe(first.x + first.width);
  expect(larger.y).toBe(first.y);
  expect(larger.width).toBe(480);
  expect(resized(first, "e", { x: 900, y: 0 }, 1.6, room).x + resized(first, "e", { x: 900, y: 0 }, 1.6, room).width).toBe(788);
});

test("a page of its own size is drawn whole", () => {
  expect(drawn({ width: 400, height: 800 }, 1, { width: 600, height: 400 })).toEqual({ width: 200, height: 400, scale: 0.5 });
  expect(drawn({ width: 300, height: 300 }, 1, { width: 600, height: 400 }).scale).toBe(1);
  expect(problem("ERR_CONNECTION_REFUSED")).toBe("Connection refused");
  expect(problem("ERR_NEW")).toBe("ERR_NEW");
});

test("a new tab offers the servers that run, and an address opens a page", async () => {
  const app = await browsing();
  await app.waitFor("Local servers");
  await app.screenshot(`${SHOTS}/start.png`);
  await app.press("role:button[node]");
  await app.waitFor("You have control");
  await gone(app, "Local servers");
  await app.screenshot(`${SHOTS}/page.png`);
  await go(app, "localhost:5173/down");
  await app.waitFor("This site can't be reached");
  await app.press("role:button[Details]");
  await app.waitFor("ERR_CONNECTION_REFUSED");
  await app.screenshot(`${SHOTS}/unreachable.png`);
  await go(app, "localhost:5173/file");
  await app.waitFor("This file can't be shown here");
  await go(app, "file:///C:/secret.txt");
  await app.waitFor("Enter an http or https URL.");
});

test("a page asks, and only who has it answers", async () => {
  const app = await browsing();
  await go(app, "localhost:5173/ask");
  await app.waitFor("Name the new order");
  await app.screenshot(`${SHOTS}/question.png`);
  await app.press("role:button[OK]");
  await gone(app, "Name the new order");
  await go(app, "localhost:5173/files");
  await app.waitFor("The page asks for files.");
  await app.press("role:button[Cancel]");
  await gone(app, "The page asks for files.");
  await go(app, "localhost:5173/berths");
  await app.waitFor("Berth 1");
  await app.press("Berth 1");
  await gone(app, "Berth 2");
  await go(app, "localhost:5173/agent");
  await app.waitFor("Agent has control");
  await app.press("role:button[Take control]");
  await app.waitFor("You have control");
  await app.press("role:button[Release control]");
  await app.waitFor("Watching");
});

test("without a browser it says why and how to go on", async () => {
  const app = await browsing();
  await go(app, "localhost:5173/bare");
  await app.waitFor("sudo apt-get install -y libnss3 libgbm1");
  await app.screenshot(`${SHOTS}/setup.png`);
  await app.press("role:button[Try again]");
  await app.waitFor("You have control");
  await go(app, "localhost:5173/broken");
  await app.waitFor("The browser is being installed.");
});

test("a note about the page waits in the composer", async () => {
  const app = await browsing();
  await go(app, "localhost:5173");
  await app.waitFor("You have control");
  await app.press("role:button[Note about the page]");
  await app.waitFor("Mark what the note is about");
  await app.press("label:Picture of the page");
  await app.waitFor("button.primary");
  await app.press("role:button[Styles]");
  await app.clear("label:Font size");
  await app.type("label:Font size", "18");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.value("label:Font size") === "18px");
  await app.type("label:Note", "Make it larger");
  await app.screenshot(`${SHOTS}/note.png`);
  await app.press("role:button[Add to message]");
  await gone(app, "role:group[Note about the page]");
  await app.waitFor("Make it larger");
  await app.screenshot(`${SHOTS}/note-in-message.png`);

  // The next one goes out at once, with the first.
  await app.press("role:button[Note about the page]");
  await app.waitFor("Mark what the note is about");
  await app.press("label:Picture of the page");
  await app.waitFor("button.primary");
  await app.press("role:button[Send now]");
  await gone(app, "role:group[Note about the page]");
  await gone(app, "Make it larger");
});

test("a text is found on the page, and its picture and video are taken along", async () => {
  const app = await browsing();
  await go(app, "localhost:5173");
  await app.waitFor("You have control");
  await app.press("label:Preview menu");
  await app.press("Find on page");
  await app.waitFor("label:Find");
  await app.type("label:Find", "berth");
  await app.waitFor("1 of 3");
  await app.keyboard.press("enter");
  await app.waitFor("2 of 3");
  await app.keyboard.press("shift+enter");
  await app.keyboard.press("shift+enter");
  await app.waitFor("3 of 3");
  await app.screenshot(`${SHOTS}/find.png`);
  await app.type("label:Find", " number nine");
  await app.waitFor("No results");
  await app.keyboard.press("escape");
  await gone(app, "label:Find");
  await app.press("label:Add a picture of the page to the message");
  await app.waitFor("browser-page.png");
  await app.press("label:Preview menu");
  await app.press("Record the page");
  await app.waitFor("label:Stop recording");
  await app.screenshot(`${SHOTS}/recording.png`);
  await app.press("label:Stop recording");
  await app.waitFor("Downloaded recording.webm");
  await gone(app, "label:Stop recording");
});

test("the console of a page is read and cleared", async () => {
  const app = await browsing();
  await go(app, "localhost:5173");
  await app.waitFor("You have control");
  await app.press("label:Preview menu");
  await app.press("Show console");
  await app.waitFor("Berth 2 has no crane");
  await app.waitFor("berths.js:7:13");
  await app.screenshot(`${SHOTS}/console.png`);
  await app.press("role:button[Clear]");
  await app.waitFor("The page has logged nothing.");
  await app.press("label:Close the console");
  await gone(app, "role:group[Console]");
  await app.press("label:Preview menu");
  await app.press("Show console");
  await app.waitFor("The page has logged nothing.");
});

test("a right click offers what the page has there", async () => {
  const app = await browsing();
  await go(app, "localhost:5173");
  await app.waitFor("You have control");
  await app.rightClick("label:Browser page");
  await app.waitFor("Copy link");
  await app.screenshot(`${SHOTS}/menu.png`);
  await app.press("Open link in new tab");
  await app.waitFor("Berth 1");
  expect(app.shows("Copy link")).toBe(false);
});

test("a device keeps its size in the panel", async () => {
  const app = await browsing({ browserDefaultViewport: { width: 375, height: 667, device: "iphone-se" } });
  await go(app, "localhost:5173");
  await app.waitFor("role:toolbar[Browser device toolbar]");
  await app.screenshot(`${SHOTS}/device.png`);
  await app.press("role:button[Rotate viewport]");
  expect(app.value("label:Viewport width")).toBe("667");
  await app.press("role:button[Lock viewport aspect ratio]");
  await app.clear("label:Viewport width");
  await app.type("label:Viewport width", "1334");
  await app.keyboard.press("enter");
  expect(app.value("label:Viewport height")).toBe("750");
  await app.press("role:button[Close device toolbar]");
  await gone(app, "role:toolbar[Browser device toolbar]");
});

test("a closed panel leaves its page floating, and closing its tab ends the page", async () => {
  const app = await browsing();
  await go(app, "localhost:5173");
  await app.waitFor("You have control");
  await app.keyboard.press("ctrl+shift+j");
  await app.waitFor("role:region[Floating browser preview]");
  await app.screenshot(`${SHOTS}/player.png`);
  await app.press("role:button[Open in right panel]");
  await gone(app, "role:region[Floating browser preview]");
  await app.waitFor("label:Address");
  await app.press("role:button[Float preview over chat]");
  await app.waitFor("role:region[Floating browser preview]");
  await app.press("role:button[Close floating preview]");
  await gone(app, "role:region[Floating browser preview]");
  // The page is still there.
  await app.keyboard.press("ctrl+shift+j");
  await app.waitFor("You have control");
  await app.press("role:button[Close Orders]");
  await gone(app, "label:Address");
  await app.keyboard.press("ctrl+shift+j");
  await app.waitFor("Recently used");
});

test("a page in its own window goes on there, and comes back over its chat", async () => {
  const app = await browsing();
  await go(app, "localhost:5173");
  await app.waitFor("You have control");
  await app.press("label:Float preview over chat");
  await app.press("label:Open in its own window");
  await app.waitUntil(() => app.windowIds().length === 2);
  await gone(app, "label:Floating browser preview");
  const id = app.windowIds()[1]!;
  await app.wait(500);
  await app.window(id).screenshot(`${SHOTS}/window.png`);
  await app.press("label:Float over the chat again");
  await app.waitUntil(() => app.windowIds().length === 1);
  await app.waitFor("label:Floating browser preview");
});

test("the settings of the browser", async () => {
  const app = await start();
  await app.press("role:button[Settings]");
  await app.press("role:button[Browser]");
  await app.waitFor("Agent browser access");
  await app.screenshot(`${SHOTS}/settings.png`);
  await app.press("role:button[Add profile]");
  await app.waitFor("label:Rename New profile");
});
