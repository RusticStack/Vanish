// Pictures of the thread panel's sections and of the tab Subagents. They need `--target`.
import { open, test, type OpenOptions } from "nsh/test";

const SLOW = 180_000;
const SHOTS = "C:/Projects/Vanish-port-audit/shots/sidebar";
const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const start = (options: OpenOptions = {}) => open("../../../App.tsx", { platform: "windows", width: 1280, height: 1000, storage: settled, ...options });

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
  await app.waitFor("Runs on its own and takes no messages");
  await app.screenshot(`${SHOTS}/agent-chat.png`);
}, SLOW);
