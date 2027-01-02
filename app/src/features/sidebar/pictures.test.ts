// Pictures of every state. They need `--target`.
import { open, test, type OpenOptions } from "nsh/test";

// Under builds the drawing is slow.
const SLOW = 180_000;
const SHOTS = ".nsh/test";
const settings = (more: object = {}) => ({ "vanish.settings": JSON.stringify({ introSeen: true, ...more }) });
/** One list instead of folders, which shows more of each thread. */
const flat = { sidebarProjectFolders: false };
const start = (options: OpenOptions = {}) => open("./sample-app.tsx", { platform: "windows", width: 1100, height: 1080, storage: settings(), ...options });

test("every state as cards", async () => {
  const app = await start({ storage: settings(flat) });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.screenshot(`${SHOTS}/states-cards.png`);
  await app.hover("role:button[Add rate limits to the public routes]");
  await app.screenshot(`${SHOTS}/hover-actions.png`);
  await app.rightClick("role:button[Refactor the event queue]");
  await app.waitFor("Archive");
  await app.screenshot(`${SHOTS}/menu.png`);
}, SLOW);

test("the notice about a short computer", async () => {
  const app = await start({ height: 780, clock: {} });
  await app.press("role:button[2 machines need attention]");
  await app.waitFor("Dismiss notice");
  await app.clock!.runFor(300);
  await app.screenshot(`${SHOTS}/machine-warning.png`);
  await app.keyboard.press("escape");
  await app.waitFor("Dismiss notice", { state: "gone" });
  await app.press("role:button[Expand chats in fix-flaky-upload]");
  await app.hover("role:button[Fix the flaky upload test]");
  await app.waitFor("Handed off from Claude");
  await app.waitFor("text:Using 6.42 GB while this machine is low on memory. Stopping it helps the rest.");
  await app.clock!.runFor(200);
  await app.screenshot(`${SHOTS}/heavy-chat.png`);
}, SLOW);

test("projects with their workspaces and agents", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.screenshot(`${SHOTS}/projects.png`);
  await app.press("role:button[Expand chats in fix-flaky-upload]");
  await app.press("role:button[Write the migration notes]");
  await app.press("role:button[Collapse chats in fix-flaky-upload]");
  await app.press("role:button[1 child worktree]");
  await app.waitFor("role:button[port-the-retry-logic]", { state: "gone" });
  await app.hover("role:button[paper-lantern, primary]");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/projects-agents-folded.png`);
  await app.rightClick("role:button[refactor/queue]");
  await app.waitFor("role:menuitem[Delete worktree…]");
  await app.wait(300);
  await app.screenshot(`${SHOTS}/projects-workspace-menu.png`);
  await app.keyboard.press("escape");
  await app.waitFor("role:menuitem[Delete worktree…]", { state: "gone" });
  await app.rightClick("role:button[paper-lantern]");
  await app.waitFor("role:menuitem[Fold all projects]");
  await app.wait(300);
  await app.screenshot(`${SHOTS}/projects-menu.png`);
  await app.press("role:menuitem[Fold all projects]");
  await app.waitFor("role:button[Write the setup guide]", { state: "gone" });
  await app.wait(400);
  await app.screenshot(`${SHOTS}/projects-folded.png`);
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
  await app.press("New project");
  await app.waitFor("label:Project name");
  await app.screenshot(`${SHOTS}/add-project-new.png`);
  await app.keyboard.press("escape");
  await app.rightClick("role:button[Refactor the event queue]");
  await app.press("role:menuitem[Move to project…]");
  await app.waitFor("role:dialog[Move thread to project]");
  await app.screenshot(`${SHOTS}/move.png`);
}, SLOW);

test("a group's dialog, and a new thread in it", async () => {
  const app = await start({ height: 780, storage: settings(flat) });
  await app.rightClick("role:button[Release 2.0]");
  await app.press("role:menuitem[Edit group…]");
  await app.waitFor("role:dialog[Edit group]");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/group.png`);
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("role:dialog[Edit group]"));
  await app.rightClick("role:button[Release 2.0]");
  await app.press("role:menuitem[New thread in group]");
  await app.waitFor("In group Release 2.0");
  await app.screenshot(`${SHOTS}/new-in-group.png`);
}, SLOW);

test("the palette's search, and a chat on a pull request", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1100, height: 780, storage: settings() });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.keyboard.press("mod+k");
  await app.waitFor("New thread in…");
  await app.screenshot(`${SHOTS}/palette.png`);
  await app.type("label:Commands", "the");
  await app.waitFor("Threads");
  await app.screenshot(`${SHOTS}/palette-search.png`);
  await app.clear("label:Commands");
  await app.type("label:Commands", "from pull request");
  await app.keyboard.press("enter");
  await app.type("label:Pull request", "#42");
  await app.waitFor("Show the tide tables offline");
  await app.screenshot(`${SHOTS}/pull-request.png`);
}, SLOW);

test("the hover card", async () => {
  const app = await start({ height: 780, clock: {} });
  await app.hover("role:button[Refactor the event queue]");
  await app.waitFor("event-queue");
  await app.clock!.runFor(200);
  await app.screenshot(`${SHOTS}/hover-card.png`);
}, SLOW);

test("the picker of the new thread's project, and a time of one's own to snooze until", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1100, height: 780, storage: settings() });
  await app.press("role:button[Project: harbor-api]");
  await app.waitFor("Add project");
  await app.screenshot(`${SHOTS}/project-picker.png`);
  await app.keyboard.press("escape");
  await app.press("role:button[or start without a project]");
  await app.waitFor("What should we work on?");
  await app.screenshot(`${SHOTS}/no-project.png`);
  await app.press("role:button[Refactor the event queue]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "snooze thread");
  await app.keyboard.press("enter");
  await app.waitFor("role:dialog[Custom snooze]");
  await app.screenshot(`${SHOTS}/snooze.png`);
}, SLOW);

test("the app: list, search, and an open chat with its thread panel", async () => {
  const everyPart = { "vanish.thread-panel": JSON.stringify({ switched: ["usage", "context", "machineLoad"] }) };
  const app = await open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: { ...settings(), ...everyPart } });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.screenshot(`${SHOTS}/list.png`);
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Claude limits]");
  await app.waitFor("5h");
  await app.screenshot(`${SHOTS}/thread-panel.png`);
  await app.press("role:button[Choose editor]");
  await app.wait(300);
  await app.screenshot(`${SHOTS}/editors.png`);
  await app.keyboard.press("escape");
  await app.type("label:Search threads", "setup");
  await app.waitFor("role:button[Write the setup guide]");
  await app.screenshot(`${SHOTS}/search.png`);
}, SLOW);

test("the title's menu, a message left behind, the way back from settling, and the last chats", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: settings() });
  await app.press("role:button[Fix the flaky upload test]");
  await app.type("label:Message", "Also look at the retries");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.press("role:header[Refactor the event queue]");
  await app.waitFor("Regenerate title");
  await app.wait(300);
  await app.screenshot(`${SHOTS}/title-menu.png`);
  await app.keyboard.press("escape");
  await app.press("role:button[Write the setup guide]");
  await app.keyboard.press("mod+shift+s");
  await app.waitFor("Settled,");
  await app.screenshot(`${SHOTS}/undo.png`);
  await app.keyboard.down("ctrl");
  await app.keyboard.press("tab");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/recent.png`);
  await app.keyboard.up("ctrl");
}, SLOW);

test("a project on its way to another computer", async () => {
  const app = await open("../../fixtures/two-servers.tsx", { platform: "windows", width: 1100, height: 900, storage: settings() });
  await app.press("role:button[Run on: This computer]");
  await app.press("role:menuitemcheckbox[Workshop (project not there)]");
  await app.press("role:button[Add it there]");
  await app.waitFor("+ 3 files");
  await app.wait(400);
  await app.screenshot(`${SHOTS}/elsewhere.png`);
}, SLOW);
