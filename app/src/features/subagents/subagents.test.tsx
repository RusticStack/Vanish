import { expect, open, test } from "nsh/test";

const settled = { "vanish.settings": JSON.stringify({ introSeen: true, threadPanelOpen: false }) };

test("the subagents of a chat are a tree, and one opens beside the chat", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1440, height: 860, storage: settled });
  await app.waitFor("role:button[Add rate limits to the public routes]");
  await app.press("role:button[Add rate limits to the public routes]");
  await app.waitFor("label:Conversation");
  await app.press("role:button[Toggle right panel]");
  await app.press("role:button[Subagents]");
  await app.waitFor("role:button[Port the tests, Needs approval]");
  expect(app.shows("2 working · 2 done · 1 failed · 5 subagents")).toBe(true);
  const parent = app.layout("role:list[Subagents] >> text:Port the tests")!;
  const child = app.layout("role:list[Subagents] >> text:Find the slow test")!;
  expect(child.x).toBeGreaterThan(parent.x);
  expect(child.y).toBeGreaterThan(parent.y);
  await app.press("role:button[Port the tests, Needs approval]");
  await app.waitFor("role:tab[Port the tests]");
});

test("a chat without subagents says so", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1440, height: 860, storage: settled });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Toggle right panel]");
  await app.press("role:button[Subagents]");
  await app.waitFor("No subagents yet");
});

test("a subagent that runs on its own has a bar in place of the message field", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1440, height: 860, storage: settled });
  await app.waitFor("role:button[Add rate limits to the public routes]");
  await app.press("role:button[Add rate limits to the public routes]");
  await app.press("role:button[Toggle right panel]");
  await app.press("role:button[Subagents]");
  await app.press("role:button[Read the old parser, Done]");
  await app.waitFor("Completed in 1m");
  await app.press("role:button[Open parent]");
  await app.waitFor("role:header[Add rate limits to the public routes]");
});
