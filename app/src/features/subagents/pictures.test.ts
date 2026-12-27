// Pictures of the thread panel's sections and of the tab Subagents. They need `--target`.
import { open, test, type OpenOptions } from "nsh/test";

const SLOW = 180_000;
const SHOTS = ".nsh/test";
const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const start = (options: OpenOptions = {}) => open("../../../App.tsx", { platform: "windows", width: 1280, height: 1000, storage: settled, ...options });

test("at work above the message field", async () => {
  const app = await start({ width: 1500 });
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("4 subagents and 1 thread working");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/strip.png`);
  await app.hover("role:button[Watch subagent: Read the queue's callers]");
  await app.wait(700);
  await app.screenshot(`${SHOTS}/strip-card.png`);
  await app.keyboard.press("alt+a");
  await app.keyboard.press("down");
  await app.wait(200);
  await app.screenshot(`${SHOTS}/strip-focus.png`);
  const narrow = await start({ width: 760 });
  await narrow.press("role:button[Refactor the event queue]");
  await narrow.waitFor("4 subagents and 1 thread working");
  await narrow.wait(400);
  await narrow.screenshot(`${SHOTS}/strip-narrow.png`);
}, SLOW);

test("the tab that opened for an agent", async () => {
  const app = await start({ width: 1500, host: {} });
  await app.press("role:button[Fix the flaky upload test]");
  await app.waitFor("id:message");
  await app.host.send("agents", { thread: "flaky", working: ["Find the race in the upload"] });
  await app.waitFor("role:tab[Subagents]");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/strip-one.png`);
}, SLOW);

test("at work on a phone", async () => {
  const app = await open("../../shell/phone/chat-app.tsx", { platform: "windows", width: 412, height: 915, safeArea: { top: 32, bottom: 24, left: 0, right: 0 }, storage: settled });
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:button[4 subagents and 1 thread working]");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/strip-phone.png`);
  await app.press("role:button[4 subagents and 1 thread working]");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/strip-phone-open.png`);
}, SLOW);

test("beside the chat", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("Lineage · 3 running");
  await app.press("role:button[Previous agents]");
  await app.screenshot(`${SHOTS}/lineage.png`);
  await app.hover("role:button[Write tests for retries]");
  await app.waitFor("Running 14 tests");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/lineage-card.png`);
  await app.hover("role:button[Open localhost:5173]");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/servers.png`);
}, SLOW);

test("in a low window the card scrolls", async () => {
  const app = await start({ height: 640 });
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("Lineage · 3 running");
  await app.screenshot(`${SHOTS}/lineage-low.png`);
}, SLOW);

test("the automations of a chat, and a side chat", async () => {
  const app = await start({ height: 1400 });
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Automations]");
  await app.screenshot(`${SHOTS}/automations.png`);
  await app.press("role:button[Why a ring buffer?]");
  await app.waitFor("role:button[Add to chat]");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/side-chat.png`);
}, SLOW);

test("the tab Subagents", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Open subagents in panel]");
  await app.waitFor("role:button[Check the migration]");
  await app.screenshot(`${SHOTS}/subagents.png`);
  await app.hover("role:button[Read the queue's callers]");
  await app.wait(700);
  await app.screenshot(`${SHOTS}/subagents-hover.png`);
  await app.press("role:button[Write tests for retries]");
  await app.waitFor("role:header[Write tests for retries]");
  await app.screenshot(`${SHOTS}/agent-chat.png`);
}, SLOW);
