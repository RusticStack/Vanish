// Pictures of every state, to compare with the web app. They need `--target`.
import { open, test, type OpenOptions } from "nsh/test";

// Under builds the drawing is slow.
const SLOW = 180_000;
const SHOTS = "C:/Projects/Vanish-port-audit/shots/sidebar";
const settings = (more: object = {}) => ({ "vanish.settings": JSON.stringify({ introSeen: true, ...more }) });
const start = (options: OpenOptions = {}) => open("./sample-app.tsx", { platform: "windows", width: 1100, height: 1080, storage: settings(), ...options });

test("every state as cards", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.screenshot(`${SHOTS}/states-cards.png`);
  await app.hover("role:button[Add rate limits to the public routes]");
  await app.screenshot(`${SHOTS}/hover-actions.png`);
  await app.rightClick("role:button[Refactor the event queue]");
  await app.waitFor("Archive");
  await app.screenshot(`${SHOTS}/menu.png`);
}, SLOW);

test("projects as folders", async () => {
  const app = await start({ storage: settings({ boringSidebarEnabled: true, boringSidebarMultilineRows: true }) });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.screenshot(`${SHOTS}/states-folders.png`);
}, SLOW);

test("the filter, and the dialogs", async () => {
  const app = await start({ height: 780 });
  await app.press("role:button[Filter threads]");
  await app.waitFor("Add project");
  await app.screenshot(`${SHOTS}/filter.png`);
  await app.press("role:menuitem[Add project]");
  await app.waitFor("role:dialog[Add project]");
  await app.waitFor("lighthouse");
  await app.screenshot(`${SHOTS}/add-project.png`);
  await app.press("Clone");
  await app.waitFor("label:Repository");
  await app.screenshot(`${SHOTS}/add-project-clone.png`);
}, SLOW);

test("the hover card", async () => {
  const app = await start({ height: 780 });
  await app.hover("role:button[Refactor the event queue]");
  await app.waitFor("event-queue");
  await app.screenshot(`${SHOTS}/hover-card.png`);
}, SLOW);

test("the picker of the new thread's project, and a time of one's own to snooze until", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1100, height: 780, storage: settings() });
  await app.press("role:button[Project: harbor-api]");
  await app.waitFor("No project");
  await app.screenshot(`${SHOTS}/project-picker.png`);
  await app.keyboard.press("escape");
  await app.press("role:button[Refactor the event queue]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "snooze thread");
  await app.keyboard.press("enter");
  await app.waitFor("role:dialog[Custom snooze]");
  await app.screenshot(`${SHOTS}/snooze.png`);
}, SLOW);

test("the app: list, search, and an open chat with its thread panel", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: settings() });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.screenshot(`${SHOTS}/list.png`);
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Claude limits]");
  await app.waitFor("5h");
  await app.screenshot(`${SHOTS}/thread-panel.png`);
  await app.type("label:Search threads", "setup");
  await app.waitFor("role:button[Write the setup guide]");
  await app.screenshot(`${SHOTS}/search.png`);
}, SLOW);
