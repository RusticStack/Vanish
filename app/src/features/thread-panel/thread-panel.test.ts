import { expect, open, test, type OpenOptions } from "nsh/test";
import { fixtureSettings } from "../settings/fixture";
import { provideSettings } from "../settings/source";

const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const start = (options: OpenOptions = {}) => open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: settled, ...options });

test("the script that ran last is the one to run again, and the action to add stands beside it", async () => {
  provideSettings(fixtureSettings());
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:button[Run Dev server]");
  await app.press("role:button[Script actions]");
  await app.press("role:menuitem[Tests]");
  await app.waitFor("role:button[Run Tests]");
  await app.press("role:button[Script actions]");
  await app.press("role:menuitem[Add project script]");
  await app.waitFor("role:dialog");
});

test("the card shows all pull requests of a chat and the agent's tasks", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("#42: Refactor the event queue");
  expect(app.shows("#40: Split the queue from the scheduler")).toBe(false);
  await app.press("Show 2 more");
  await app.waitFor("#40: Split the queue from the scheduler");
  await app.rightClick("label:Thread details");
  await app.press("role:menuitemcheckbox[Agent tasks]");
  await app.waitFor("Drop the oldest entry when the buffer is full, and count what was dropped");
  await app.press("label:Expand tasks, 2 of 4 completed");
  await app.waitFor("Test wrap-around and overflow");
});

test("a part of the card moves with its grip and stays there for every chat", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("label:Move Lineage and side chats");
  const card = () => app.texts("label:Thread details").join();
  const before = card();
  expect(before.indexOf("Servers")).toBeLessThan(before.indexOf("Automations"));
  await app.drag("label:Move Automations", "label:Move Servers");
  await app.waitUntil(() => card().indexOf("Automations") < card().indexOf("Servers"));
  await app.press("role:button[Fix the flaky upload test]");
  await app.press("role:button[Refactor the event queue]");
  await app.waitUntil(() => card().includes("Automations"));
  expect(card().indexOf("Automations")).toBeLessThan(card().indexOf("Servers"));
});

test("the limits and the machine's load show once they are chosen", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.rightClick("label:Thread details");
  await app.press("role:menuitemcheckbox[Usage limits]");
  await app.press("role:button[Claude limits]");
  await app.waitFor("5h");
  await app.rightClick("label:Thread details");
  await app.press("role:menuitemcheckbox[Machine load]");
  await app.waitFor("28.2 GB / 32.0 GB");
});

test("what a chat used shows once it is chosen, with the parts behind it", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.rightClick("label:Thread details");
  await app.press("role:menuitemcheckbox[Tokens and cost]");
  await app.waitFor("$5.41");
  await app.press("role:button[/Cost of this chat/]");
  await app.waitFor("claude-haiku-5-5");
  await app.waitFor("Cache write");
});

test("the agents and side chats of a chat show beside it, and one can be stopped", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("Lineage · 3 running");
  // Stop shows under the pointer and is in the row's menu as well.
  await app.rightClick("role:button[Read the queue's callers]");
  await app.press("role:menuitem[Stop subagent]");
  await app.waitFor("Lineage · 2 running");
  await app.press("role:button[Collapse Compare three designs]");
  await app.waitFor("role:button[Check]", { state: "gone" });
  await app.press("role:button[Why a ring buffer?]");
  await app.waitFor("role:tab[Why a ring buffer?]");
  await app.waitFor("role:button[Delete side chat]");
  await app.press("role:button[Add to chat]");
  // In its tab, in its title line, and now in the message to the chat it belongs to.
  await app.waitUntil(() => app.texts().filter((text) => text === "Why a ring buffer?").length === 3);
});

test("the tab Subagents lists the agents of agents and folds workflows", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Open subagents in panel]");
  await app.waitFor("role:button[Check the migration]");
  await app.waitFor("4 working · 3 done · 1 failed · 8 subagents");
  await app.press("role:button[Review the public API]");
  await app.waitFor("role:button[Open parent]");
  await app.press("role:button[Back to subagents]");
  await app.press("role:button[Check]");
  await app.waitFor("role:button[Ring buffer]", { state: "gone" });
});

test("beside a new chat the panel offers its folder, scripts and branch", async () => {
  const app = await start();
  await app.waitFor("role:header[New thread]");
  await app.waitFor("role:button[Open in VS Code]");
  await app.waitFor("role:button[Script actions]");
  await app.press("role:button[Toggle thread panel]");
  await app.waitFor("role:button[Script actions]", { state: "gone" });
  await app.press("role:button[Toggle thread panel]");
  await app.press("role:button[Run Dev server]");
  await app.waitFor("text:pnpm: not found");
});

test("the thread panel fits beside a chat at 1280 and a draft survives a narrower window", async () => {
  const app = await start();
  const scripts = "role:button[Script actions]";
  const draft = "Check the retries too";
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor(scripts);
  await app.type("label:Message", draft);
  await app.setViewport(1200, 760);
  await app.waitFor(scripts, { state: "gone" });
  await app.press("role:button[Toggle thread panel]");
  await app.waitFor(scripts);
  await app.keyboard.press("escape");
  await app.waitFor(scripts, { state: "gone" });
  expect(app.value("label:Message")).toBe(draft);
  await app.setViewport(1280, 800);
  await app.waitFor(scripts);
  expect(app.value("label:Message")).toBe(draft);
});

test("the automations of a chat show beside it, and one can be paused", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Automations]");
  await app.press("role:switch[Pause Triage new issues]");
  await app.waitFor("role:switch[Resume Triage new issues]");
  await app.press("role:button[Edit Triage new issues]");
  await app.waitFor("Edit scheduled task");
});
