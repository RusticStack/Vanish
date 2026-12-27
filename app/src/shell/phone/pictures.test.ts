// Pictures of the phone's screens in a window as large as one. They need `--target`.
import { open, test, type App, type OpenOptions } from "nsh/test";

const SLOW = 180_000;
const SHOTS = ".nsh/test";
const settings = (more: object = {}) => ({ "vanish.settings": JSON.stringify({ introSeen: true, ...more }) });
const size = { width: 412, height: 915, safeArea: { top: 32, bottom: 24, left: 0, right: 0 } };
const start = (entry = "./sample-app.tsx", options: OpenOptions = {}) => open(entry, { platform: "windows", ...size, storage: settings(), ...options });
const shot = (app: App, name: string) => app.screenshot(`${SHOTS}/${name}.png`);

test("the first start", async () => {
  const app = await start("./first-app.tsx");
  await app.waitFor("Which computer runs your agents?");
  await shot(app, "welcome");
  for (const host of ["offline", "untailed", "nowhere", "example.com", "asleep", "empty", "router", "alias", "office", "?"]) {
    await app.clear("label:Computer");
    await app.type("label:Computer", host);
    await app.press(app.shows("Try again") ? "Try again" : "Connect");
    await app.waitFor("Try again");
    await shot(app, `welcome-${host === "?" ? "wrong" : host}`);
  }
  await app.clear("label:Computer");
  await app.type("label:Computer", "studio-pc");
  await app.press("Connect");
  await app.waitFor("Turn on notifications");
  await shot(app, "welcome-notices");
}, SLOW);

test("the list", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await shot(app, "chats");
  await app.press("role:button[4 agents]");
  await app.press("role:button[1 child]");
  await app.waitFor("role:button[port-the-retry-logic]", { state: "gone" });
  await app.wait(400);
  await shot(app, "chats-agents-folded");
  await app.rightClick("role:button[refactor/queue]");
  await app.waitFor("Delete worktree…");
  await app.wait(400);
  await shot(app, "chats-workspace-menu");
  await app.keyboard.press("escape");
  await app.press("role:button[Fold all projects]");
  await app.waitFor("role:button[Write the setup guide]", { state: "gone" });
  await app.wait(400);
  await shot(app, "chats-folded");
  await app.press("role:button[Unfold all projects]");
  await app.waitFor("role:button[Write the setup guide]");
  await app.press("label:Search chats");
  await app.type("label:Search chats", "flick");
  await app.waitUntil(() => !app.shows("Write the setup guide"));
  await shot(app, "chats-search");
  await app.press("label:Go back");
  await app.waitFor("Write the setup guide");
  await app.press("label:Filter threads");
  await shot(app, "chats-filter");
}, SLOW);

test("a chat", async () => {
  const app = await start("./chat-app.tsx");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  await shot(app, "chat");
  await app.press("role:button[Worked for 1m 4s]");
  await app.wait(400);
  await shot(app, "chat-work");
  await app.press("label:Branch, changes and scripts");
  await app.waitFor("role:dialog[This chat]");
  await shot(app, "chat-about");
}, SLOW);

test("a chat that needs an answer", async () => {
  const app = await start("./chat-app.tsx");
  await app.press("role:button[Add rate limits to the public routes]");
  await app.waitFor("role:header[Add rate limits to the public routes]");
  await shot(app, "chat-approval");
  await app.press("label:Go back");
  await app.press("role:button[Why does the sidebar flicker on resize?]");
  await app.waitFor("role:header[Why does the sidebar flicker on resize?]");
  await shot(app, "chat-question");
}, SLOW);

test("what the composer opens", async () => {
  const app = await start("./chat-app.tsx");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.press("Opus 5.6");
  await shot(app, "chat-model");
}, SLOW);

test("what waits for a chat or a computer", async () => {
  const app = await start("./chat-app.tsx", { host: {} });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.host.send("shared", { paths: ["/cache/shared/holiday.jpg"] });
  await app.waitFor("Choose a chat");
  await shot(app, "chats-shared");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("holiday.jpg");
  await app.press("label:Attach");
  await app.waitFor("Camera");
  await shot(app, "chat-attach");
  await app.press("Camera");
  await app.host.send("composer", { thread: "queue", set: { connected: false } });
  await app.type("id:message", "Look at this");
  await app.press("Send");
  await app.waitFor("Sent once your computer is back");
  await shot(app, "chat-later");
}, SLOW);

test("the surfaces of a chat", async () => {
  const app = await start("./chat-app.tsx");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.press("label:Files");
  await app.waitFor("role:header[Files]");
  await shot(app, "files");
  await app.press("label:Go back");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.press("label:Terminal");
  await app.waitFor("role:header[Terminal]");
  await shot(app, "terminal");
  await app.press("label:Go back");
  await app.press("label:Refactor the event queue. Actions");
  await app.press("Browser");
  await app.wait(1000);
  await shot(app, "browser");
}, SLOW);

test("reading files and changes", async () => {
  const app = await start("./chat-app.tsx");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.press("label:Branch, changes and scripts");
  await app.waitFor("role:dialog[This chat]");
  await app.press("Changes");
  await app.wait(1500);
  await shot(app, "diff");
  await app.press("worker.ts");
  await app.wait(1000);
  await shot(app, "diff-file");
  await app.press("label:Go back");
  await app.waitFor("worker.ts");
  await app.press("label:Go back");
  await app.press("label:Branch, changes and scripts");
  await app.waitFor("role:dialog[This chat]");
  await app.press("id:git-menu");
  await app.press("Commit");
  await app.wait(800);
  await shot(app, "commit");
}, SLOW);

test("the branch and the project", async () => {
  const app = await start("./chat-app.tsx");
  await app.press("role:button[Refactor the event queue]");
  await app.press("label:Branch, changes and scripts");
  await app.waitFor("role:dialog[This chat]");
  await app.press("refactor/queue");
  await app.waitFor("label:Search refs");
  await shot(app, "branches");
}, SLOW);

test("the project of a new chat", async () => {
  const app = await start("./chat-app.tsx");
  await app.press("label:New chat");
  await app.waitFor("What should we build in");
  await app.press("harbor-api");
  await app.wait(500);
  await shot(app, "new-chat-project");
}, SLOW);

test("the tabs", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.press("role:tab[Workflows]");
  await app.wait(500);
  await shot(app, "workflows");
  await app.press("Folders open faster in the file tree");
  await app.wait(500);
  await shot(app, "workflow-run");
  await app.press("label:Back to the list");
  await app.press("Release 0.26.0");
  await app.wait(500);
  await shot(app, "workflow-question");
  await app.press("label:Back to the list");
  await app.press("role:tab[Usage]");
  await shot(app, "usage");
  await app.press("role:tab[Settings]");
  await app.waitFor("Computers");
  await shot(app, "settings");
  await app.press("Computers");
  await app.waitFor("Studio PC");
  await shot(app, "computers");
}, SLOW);

test("a new chat", async () => {
  const app = await start();
  await app.press("label:New chat");
  await app.waitFor("What should we build in");
  await shot(app, "new-chat");
}, SLOW);

test("every settings page", async () => {
  const app = await start("./chat-app.tsx");
  await app.press("role:tab[Settings]");
  for (const page of ["General", "Appearance", "Notifications", "Chat", "Diffs", "Providers", "Tools", "Threads", "Scheduled tasks", "Projects", "Source control", "Worktrees", "Computers", "Maintenance", "Archive", "About"]) {
    if (!app.shows(page)) continue;
    await app.press(page);
    await app.waitFor(`role:header[${page}]`);
    await app.wait(150);
    await shot(app, `settings-${page.toLowerCase().replaceAll(" ", "-")}`);
    await app.press("label:Go back");
    await app.waitFor("role:tab[Settings]");
  }
}, SLOW);

test("a tablet", async () => {
  const wide = { width: 1280, height: 800 };
  const app = await start("./chat-app.tsx", wide);
  await app.waitFor("label:Sidebar");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("id:message");
  await shot(app, "tablet");
  await app.press("label:Toggle right panel");
  await app.press("Diff");
  await app.press("label:Diff options");
  await app.press("File tree");
  await shot(app, "tablet-diff");
  await app.press("Opus 5.6");
  await app.waitFor("label:Search models");
  await shot(app, "tablet-model");
  await app.press("Haiku 5.5");
  await app.waitUntil(() => !app.shows("label:Search models"));
  await app.press("label:Diff options");
  await app.waitFor("Side by side");
  await shot(app, "tablet-menu");
}, SLOW);

test("an unfolded phone", async () => {
  const app = await start("./chat-app.tsx", { width: 674, height: 841 });
  await app.waitFor("label:Sidebar");
  await shot(app, "unfolded");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("id:message");
  await shot(app, "unfolded-chat");
  await app.press("label:Settings");
  await shot(app, "unfolded-settings");
}, SLOW);
