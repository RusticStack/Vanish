// The subagents at work above the message field, and the tab that opens for them.
import { expect, open, test, type OpenOptions } from "nsh/test";
import type { AgentsChange } from "./fixture";

const start = (options: OpenOptions = {}) =>
  open("../../../App.tsx", { platform: "windows", width: 1500, height: 900, storage: { "vanish.settings": JSON.stringify({ introSeen: true }) }, host: {}, ...options });
type App = Awaited<ReturnType<typeof start>>;

const queue = "Refactor the event queue";
const flaky = "Fix the flaky upload test";
const message = "id:message";
const tab = "role:tab[Subagents]";
const watch = (name: string) => `role:button[Watch subagent: ${name}]`;
const change = (app: App, what: Omit<AgentsChange, "thread">) => app.host.send("agents", { thread: "flaky", ...what } satisfies AgentsChange);
const stops = (app: App) => (JSON.parse(app.storage()["fixture.composer.sent"] ?? "[]") as { command: string }[]).filter((entry) => entry.command === "stop").length;

async function openChat(app: App, title: string) {
  await app.press(`role:button[${title}]`);
  await app.waitFor(message);
}

/** The next key goes to the text. */
async function writes(app: App) {
  const before = app.value(message)!;
  await app.keyboard.press("backspace");
  await app.waitUntil(() => app.value(message) === before.slice(0, -1));
}

test("the keyboard goes to the agents at work, opens one and stops one", async () => {
  const app = await start();
  await openChat(app, queue);
  await app.waitFor("4 subagents and 1 thread working");
  await app.waitFor("12 tools · 45k tokens");
  // They worked before the chat was opened, so nothing opens by itself.
  expect(app.shows(tab)).toBe(false);
  await app.keyboard.press("alt+a");
  await app.keyboard.press("down");
  await app.keyboard.press("enter");
  await app.waitFor("role:header[Check the migration]");
  await app.keyboard.press("alt+a");
  await app.keyboard.press("x");
  await app.waitFor(watch("Write tests for retries"), { state: "gone" });
  // The next one has the keyboard now.
  await app.keyboard.press("delete");
  await app.waitFor(watch("Check the migration"), { state: "gone" });
  expect(app.shows(watch("Read the queue's callers"))).toBe(true);
});

test("a thread that the agent started stands there and can be stopped", async () => {
  const app = await start();
  await openChat(app, queue);
  await app.press("role:button[Stop thread: Write the release notes]");
  await app.waitFor("4 subagents working");
  // It stays among the threads that belong to this one.
  await app.waitFor("role:button[Write the release notes]");
});

test("Escape leaves the agents for the text and stops nothing", async () => {
  const app = await start();
  await openChat(app, flaky);
  await app.type(message, "draft");
  await change(app, { working: ["Find the race"] });
  await app.waitFor("1 subagent working");
  await app.keyboard.press("alt+a");
  await app.keyboard.press("escape");
  await writes(app);
  // After the last agent the text has the keyboard again too.
  await app.keyboard.press("alt+a");
  await change(app, { working: [] });
  await app.waitFor("1 subagent working", { state: "gone" });
  await writes(app);
  expect(stops(app)).toBe(0);
});

test("an agent that starts opens the tab, until the user closes it", async () => {
  const app = await start();
  await openChat(app, flaky);
  await app.type(message, "draft");
  await change(app, { working: ["Find the race"] });
  await app.waitFor(tab);
  await writes(app);
  await app.press("role:button[Close Subagents]");
  await app.waitFor(tab, { state: "gone" });
  await app.waitUntil(() => (app.storage()["vanish.panels"] ?? "").includes('"agentsClosed":true'));

  const again = await start({ storage: app.storage() });
  await openChat(again, flaky);
  await again.waitFor(message);
  await change(again, { status: "idle" });
  await change(again, { status: "running", working: ["Find the race"] });
  await again.waitFor(watch("Find the race"));
  expect(again.shows(tab)).toBe(false);
});

test("the tab does not open over another one, where there is no room, or with the setting off", async () => {
  const other = await start();
  await openChat(other, flaky);
  await other.keyboard.press("mod+alt+b");
  await other.waitFor("role:button[Close right panel]");
  await change(other, { working: ["Find the race"] });
  await other.waitFor(watch("Find the race"));
  expect(other.shows(tab)).toBe(false);
  const off = JSON.stringify({ introSeen: true, proactiveSubagentsEnabled: false });
  for (const options of [{ width: 1100 }, { storage: { "vanish.settings": off } }]) {
    const app = await start(options);
    await openChat(app, flaky);
    await change(app, { working: ["Find the race"] });
    await app.waitFor(watch("Find the race"));
    expect(app.shows(tab)).toBe(false);
  }
});
