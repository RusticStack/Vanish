import { expect, open, test, type OpenOptions } from "nsh/test";

const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const start = (options: OpenOptions = {}) => open("../../../App.tsx", { platform: "windows", width: 1100, height: 780, storage: settled, ...options });

test("the list shows pinned, active and settled threads with what they wait for", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.waitFor("Approval");
  await app.waitFor("Input");
  await app.waitFor("Failed");
  await app.waitFor("role:button[Settled]");
});

test("settling the open thread moves on to the next one, and undo brings it back", async () => {
  const app = await start();
  await app.press("role:button[Fix the flaky upload test]");
  await app.waitFor("role:header[Fix the flaky upload test]");
  await app.keyboard.press("mod+shift+s");
  await app.waitFor("role:header[Add rate limits to the public routes]");
  await app.press("undo");
  await app.waitUntil(() => !app.shows("undo"));
});

test("search narrows the list to the threads whose title matches", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.type("label:Search threads", "setup");
  await app.waitFor("role:button[Write the setup guide]");
  expect(app.shows("role:button[Refactor the event queue]")).toBe(false);
});

test("a thread's details go when it is opened, and come back with the pointer", async () => {
  const app = await start();
  const row = "role:button[Seed the database with sample orchards]";
  await app.hover(row);
  await app.waitFor("Error occurred");
  await app.press(row);
  await app.waitUntil(() => !app.shows("Error occurred"));
  // Longer than a resting pointer takes to open them.
  await app.wait(1000);
  expect(app.shows("Error occurred")).toBe(false);
  await app.hover("role:button[Write the setup guide]");
  await app.hover(row);
  await app.waitFor("Error occurred");
});

test("a title being typed stays while its thread goes on changing", async () => {
  const app = await open("./sample-app.tsx", { platform: "windows", width: 1100, height: 780, storage: settled });
  await app.rightClick("role:button[Fix the flaky upload test]");
  await app.press("role:menuitem[Rename…]");
  await app.clear("label:Thread title");
  await app.type("label:Thread title", "Upload test");
  await app.wait(1000);
  expect(app.value("label:Thread title")).toBe("Upload test");
});
