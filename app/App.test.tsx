import { expect, open, test, type OpenOptions } from "nsh/test";

/** A run that follows one that broke off. Headless runs write no log of their own. */
const afterCrash = {
  "vanish-native": { "Diagnostics.start": { uncleanEnd: true } },
};

/** A start that is not the first, so no intro covers the app. */
const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };

const start = (options: OpenOptions = {}) =>
  open("./App.tsx", { platform: "windows", width: 1280, height: 800, storage: settled, ...options });

const intro = "role:dialog[Vanish intro]";

test("the first start plays the intro, any key skips it, and it is not shown again", async () => {
  const app = await start({ storage: {} });
  await app.waitFor(intro);
  await app.keyboard.press("a");
  await app.waitUntil(() => !app.shows(intro));
  await app.waitUntil(() => app.storage()["vanish.settings"]?.includes('"introSeen":true') ?? false);
  const again = await start({ storage: app.storage() });
  await again.waitFor("Refactor the event queue");
  expect(again.shows(intro)).toBe(false);
});

test("a press skips the intro", async () => {
  const app = await start({ storage: {} });
  await app.waitFor(intro);
  await app.press("label:Skip intro");
  await app.waitUntil(() => !app.shows(intro));
});

test("with reduced motion the intro is the finished picture and leaves by itself", async () => {
  const app = await start({ storage: {}, reducedMotion: true });
  await app.waitFor(intro);
  await app.waitUntil(() => !app.shows(intro), { timeout: 4000 });
});

test("a key skips the finished picture too", async () => {
  const app = await start({ storage: {}, reducedMotion: true });
  await app.waitFor(intro);
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows(intro));
});

test("a thread opens from the sidebar, and back and forward move between pages", async () => {
  const app = await start();
  await app.waitFor("What should we build in harbor-api?");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.keyboard.press("mod+[");
  await app.waitFor("What should we build in harbor-api?");
  await app.keyboard.press("mod+]");
  await app.waitFor("role:header[Refactor the event queue]");
});

test("shortcuts toggle the sidebar, the terminal and the right panel", async () => {
  const app = await start();
  await app.waitFor("Refactor the event queue");
  await app.keyboard.press("mod+b");
  await app.waitUntil(() => !app.shows("role:navigation[Sidebar]"));
  await app.keyboard.press("mod+b");
  await app.waitFor("role:navigation[Sidebar]");
  await app.keyboard.press("mod+j");
  await app.waitFor("role:region[Terminal drawer]");
  await app.keyboard.press("mod+alt+b");
  await app.waitFor("Open a surface");
  await app.keyboard.press("d");
  await app.waitFor("label:Close Diff");
});

test("the command palette runs a command and finds a thread", async () => {
  const app = await start();
  await app.waitFor("Refactor the event queue");
  await app.keyboard.press("mod+k");
  await app.waitFor("role:dialog[Command palette]");
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("role:dialog[Command palette]"));
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "usage");
  await app.keyboard.press("enter");
  await app.waitFor("role:header[Usage]");
});

test("mod+comma opens the settings", async () => {
  const app = await start();
  await app.waitFor("Refactor the event queue");
  await app.keyboard.press("mod+,");
  await app.waitFor("role:header[General]");
});

test("a link opens what it names and nothing else", async () => {
  const app = await start();
  await app.waitFor("Refactor the event queue");
  await app.openWithUrl("vanish://thread/local/docs");
  await app.waitFor("role:header[Write the setup guide]");
  await app.openWithUrl("vanish://thread/local/../../secrets");
  await app.openWithUrl("vanish://settings/about");
  await app.waitFor("role:header[About]");
});

test("a link can carry a text, which waits in the message and takes nobody's words", async () => {
  const app = await start();
  await app.waitFor("Refactor the event queue");
  await app.openWithUrl("vanish://new?prompt=Write%20the%20notes");
  await app.waitUntil(() => app.value("label:Message") === "Write the notes");
  await app.openWithUrl("vanish://thread/local/docs?prompt=Check%20the%20links");
  await app.waitFor("role:header[Write the setup guide]");
  await app.waitUntil(() => app.value("label:Message") === "Check the links");
  await app.openWithUrl("vanish://thread/local/docs?prompt=Something%20else");
  await app.waitFor("Linked prompt ready");
  expect(app.value("label:Message")).toBe("Check the links");
  await app.press("role:button[Replace draft]");
  await app.waitUntil(() => app.value("label:Message") === "Something else");
});

test("what is typed is saved as it is typed", async () => {
  const app = await start();
  await app.waitFor("Refactor the event queue");
  await app.type("label:Message", "half a thought");
  await app.waitUntil(() => app.storage()["vanish.draft.new/local/harbor"] === "half a thought");
  const again = await start({ storage: app.storage() });
  await again.waitUntil(() => again.value("label:Message") === "half a thought");
});

test("after an unclean end the app says so and offers the log", async () => {
  const app = await start({ modules: afterCrash });
  await app.waitFor("Vanish did not close normally last time");
  await app.press("role:button[Open log]");
});

test("deleting a thread asks first", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "delete thread");
  await app.keyboard.press("enter");
  await app.waitFor("role:alertdialog[Delete “Refactor the event queue”?]");
  await app.press("role:button[Delete]");
  await app.press("role:alertdialog[Delete the worktree too?] >> role:button[Keep worktree]");
  await app.waitUntil(() => !app.shows("Refactor the event queue"));
});

test("a thread's pull request shows its state and opens GitHub", async () => {
  const app = await start();
  await app.press("role:button[Pull request #41, draft, checks failing: open on GitHub]");
  await app.waitUntil(() => app.openedUrls().includes("https://github.com/example/harbor-api/pull/41"));
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  expect(app.count("role:button[Pull request #42, open, checks passed: open on GitHub]")).toBe(2);
});

test("the shell fills the window, and an open panel stays inside it", async () => {
  const app = await start({ width: 1100, height: 780 });
  await app.waitFor("Refactor the event queue");
  expect(app.layout("role:navigation[Sidebar]")!.height).toBe(780);
  await app.keyboard.press("mod+alt+b");
  await app.waitFor("role:region[Right panel]");
  const panel = app.layout("role:region[Right panel]")!;
  expect(panel.x + panel.width).toBeLessThanOrEqual(1100);
});
