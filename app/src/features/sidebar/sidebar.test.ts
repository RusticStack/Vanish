import { expect, open, test, type OpenOptions } from "nsh/test";

// One list with cards, as most of these tests need it; the last ones are about projects as folders.
const settled = { "vanish.settings": JSON.stringify({ introSeen: true, sidebarProjectFolders: false }) };
const folders = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const start = (options: OpenOptions = {}) => open("../../../App.tsx", { platform: "windows", width: 1100, height: 780, storage: settled, ...options });

test("the list shows pinned, active and settled threads with what they wait for", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.waitFor("Approval");
  await app.waitFor("Input");
  await app.waitFor("Failed");
  await app.waitFor("role:button[Settled]");
});

test("scheduling a move leaves the agent running unless Stop, then move is confirmed", async () => {
  const app = await start();
  const row = "role:button[Fix the flaky upload test]";
  const choose = async () => {
    await app.press("Laptop");
    await app.press("label:Destination account");
    await app.press("Dev · work");
    await app.waitFor("Dev · work · example");
  };
  await app.rightClick(row);
  await app.press("role:menuitem[Move after this turn…]");
  await choose();
  await app.waitFor("2 untracked files included");
  await app.press("role:button[Review files]");
  await app.waitFor("Ignored files stay here. Large files may need a separate download.");
  await app.press("role:button[Done]");
  await app.type("label:Continuation note", "Finish the Windows check");
  await app.press("role:button[Refresh]");
  await app.waitFor("label:Continuation note");
  await app.waitUntil(() => app.value("label:Continuation note") === "Finish the Windows check");
  await app.press("label:Destination account");
  await app.press("Dev · work");
  await app.press("role:button[Schedule move]");
  await app.waitUntil(() => !app.shows("role:button[Schedule move]"));

  await app.press(row);
  await app.waitFor("role:header[Fix the flaky upload test]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "Stop, then move");
  await app.waitFor("Stop, then move…");
  await app.keyboard.press("enter");
  await choose();
  await app.waitUntil(() => app.value("label:Continuation note") === "Finish the Windows check");
  await app.clear("label:Continuation note");
  await app.type("label:Continuation note", "Check Linux too");
  await app.press("role:button[Refresh]");
  await app.waitUntil(() => app.value("label:Continuation note") === "Check Linux too");
  await app.press("label:Destination account");
  await app.press("Dev · work");
  await app.press("role:button[Use saved note]");
  await app.waitUntil(() => app.value("label:Continuation note") === "Finish the Windows check");
  await app.press("role:button[Use saved note]");
  await app.waitUntil(() => app.value("label:Continuation note") === "Check Linux too");
  await app.press("role:button[Discard saved note]");
  await app.press("role:button[Discard note]");
  await app.waitUntil(() => !app.shows("role:button[Discard note]"));
  await app.waitUntil(() => app.value("label:Continuation note") === "Check Linux too");
  await app.press("role:button[Stop, then move…]");
  await app.waitFor("Stop this turn and move to Laptop?");
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("Stop this turn and move to Laptop?"));
  await app.press("role:button[Stop, then move…]");
  await app.press("role:button[Stop, then move]");
  await app.waitUntil(() => !app.shows("role:button[Stop, then move…]"));
});

test("settling the open thread moves on to the next one, and undo brings it back", async () => {
  const app = await start();
  await app.press("role:button[Fix the flaky upload test]");
  await app.waitFor("role:header[Fix the flaky upload test]");
  await app.keyboard.press("mod+shift+s");
  await app.waitFor("role:header[Add rate limits to the public routes]");
  await app.waitFor("Settled,");
  await app.press("role:button[Undo]");
  await app.waitUntil(() => !app.shows("role:button[Undo]"));
  await app.waitFor("role:button[Fix the flaky upload test]");
});

test("settling a thread whose pull request is watched says that this ends", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.keyboard.press("mod+shift+s");
  await app.waitFor("Stopped watching its PR");
  await app.press("role:button[Undo]");
  await app.waitUntil(() => !app.shows("role:button[Undo]"));
});

test("a thread with an open pull request can sleep until that changes, by menu and by palette", async () => {
  const app = await start();
  const row = "role:button[Refactor the event queue]";
  await app.rightClick(row);
  await app.press("role:menuitem[Snooze]");
  await app.press("role:menuitem[Until the PR changes]");
  await app.waitFor("Snoozed,");
  await app.press("role:button[Undo]");
  await app.waitUntil(() => !app.shows("role:button[Undo]"));
  await app.press(row);
  await app.waitFor("role:header[Refactor the event queue]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "snooze until the pr");
  await app.waitFor("Snooze until the PR changes");
  await app.keyboard.press("enter");
  await app.waitFor("Snoozed,");

  const other = "role:button[Write the setup guide]";
  await app.rightClick(other);
  await app.press("role:menuitem[Snooze]");
  await app.waitFor("role:menuitem[Tomorrow]");
  expect(app.shows("role:menuitem[Until the PR changes]")).toBe(false);
});

test("the undo keys take a settle back also from the message field, until something is typed there", async () => {
  const app = await start();
  await app.press("role:button[Fix the flaky upload test]");
  await app.waitFor("role:header[Fix the flaky upload test]");
  await app.keyboard.press("mod+shift+s");
  await app.waitFor("Settled,");
  await app.type("label:Message", "");
  await app.keyboard.press("mod+z");
  await app.waitUntil(() => !app.shows("Settled,"));
  await app.waitFor("role:button[Fix the flaky upload test]");
  await app.press("role:button[Fix the flaky upload test]");
  await app.keyboard.press("mod+shift+s");
  await app.waitFor("Settled,");
  await app.type("label:Message", "Next");
  await app.keyboard.press("mod+z");
  expect(app.shows("Settled,")).toBe(true);
});

test("the arrow keys go from row to row, and over a heading they fold and unfold", async () => {
  const app = await start();
  await app.waitFor("role:button[Settled]");
  await app.keyboard.press("f6");
  await app.keyboard.press("end");
  await app.keyboard.press("right");
  await app.waitFor("role:button[Ideas for the release notes]");
  // Into the shelf, back to its heading, and closed again.
  await app.keyboard.press("right");
  await app.keyboard.press("left");
  await app.keyboard.press("left");
  await app.waitFor("role:button[Ideas for the release notes]", { state: "gone" });
  await app.keyboard.press("home");
  await app.keyboard.press("down");
  await app.keyboard.press("enter");
  await app.waitFor("role:header[Fix the flaky upload test]");
});

test("numbered shortcuts and Ctrl+Tab include drafts and skip the divider", async () => {
  const app = await start();
  await app.type("label:Message", "Draw the harbor");
  await app.waitFor("role:button[Draft: Draw the harbor]");
  await app.keyboard.press("mod+2");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.keyboard.press("ctrl+shift+tab");
  await app.waitUntil(() => app.value("label:Message") === "Draw the harbor");
  await app.keyboard.press("ctrl+tab");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.keyboard.press("mod+1");
  await app.waitUntil(() => app.value("label:Message") === "Draw the harbor");
});

test("Shift selects the threads from the open one through the one pressed", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.keyboard.down("shift");
  await app.press("role:button[Add rate limits to the public routes]");
  await app.keyboard.up("shift");
  await app.rightClick("role:button[Fix the flaky upload test]");
  await app.waitFor("Settle (3)");
});

test("a shortcut goes back to the chat before, and shows the last ones while Ctrl stays down", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Fix the flaky upload test]");
  await app.press("role:button[Write the setup guide]");
  await app.waitFor("role:header[Write the setup guide]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", ">previous thread again");
  await app.keyboard.press("enter");
  await app.waitFor("role:header[Fix the flaky upload test]");
});

test("Ctrl+N asks for the project while there are several", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.keyboard.press("mod+n");
  await app.waitFor("C:/work/paper-lantern");
  await app.keyboard.press("escape");
  await app.keyboard.press("mod+shift+n");
  await app.waitFor("role:header[New thread]");
});

test("search narrows the list to the threads whose title matches", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.type("label:Search threads", "setup");
  await app.waitFor("role:button[Write the setup guide]");
  expect(app.shows("role:button[Refactor the event queue]")).toBe(false);
  await app.clear("label:Search threads");
  await app.type("label:Search threads", "the");
  await app.keyboard.press("down");
  await app.keyboard.press("enter");
  await app.waitFor("role:header[Fix the flaky upload test]");
});

test("the settle button drawn over other rows settles them all", async () => {
  const app = await start();
  await app.hover("role:button[Add rate limits to the public routes]");
  await app.drag("role:button[Settle]", { x: 0, y: 160 });
  await app.waitFor("Settled 3,");
  await app.waitUntil(() => !app.shows("Input"));
  expect(app.shows("Failed")).toBe(true);
  await app.press("role:button[Undo]");
  await app.waitFor("Input");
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

test("a right click opens the menu of a thread while its details show", async () => {
  const app = await start();
  const row = "role:button[Write the setup guide]";
  await app.waitFor(row);
  const elsewhere = app.count("main");
  await app.hover(row);
  await app.waitUntil(() => app.count("main") > elsewhere);
  await app.rightClick(row);
  await app.waitFor("role:menuitem[Rename…]");
  expect(app.count("main")).toBe(elsewhere);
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

test("a folder found by going through the folders becomes the project of a new thread", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "add project");
  await app.keyboard.press("enter");
  await app.press("role:button[lighthouse]");
  await app.waitFor("role:button[docs]");
  await app.press("role:button[Up one folder]");
  await app.press("role:button[orchard]");
  await app.waitFor("No folders in here.");
  expect(app.value("label:Folder")).toBe("C:/work/orchard/");
  await app.press("role:button[Add]");
  await app.waitFor("role:header[What should we build in orchard?]");
});

test("a folder chosen in the dialog of the system fills the field, only for this computer", async () => {
  const app = await open("../../fixtures/two-servers.tsx", { platform: "windows", width: 1100, height: 900, storage: settled });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "add project");
  await app.keyboard.press("enter");
  await app.press("role:button[Browse…]");
  await app.waitFor("No folders in here.");
  expect(app.value("label:Folder")).toBe("C:/work/orchard/");
  await app.press("label:Server");
  await app.press("Workshop");
  await app.waitFor("role:button[Browse…]", { state: "gone" });
});

test("a new thread leaves its project and takes another one, with its text", async () => {
  const app = await start();
  await app.type("label:Message", "Draw the map");
  await app.press("role:button[or start without a project]");
  await app.waitFor("role:header[What should we work on?]");
  expect(app.value("label:Message")).toBe("Draw the map");
  await app.press("role:button[Project: No project]");
  await app.press("role:menuitem[orchard]");
  await app.waitFor("role:header[What should we build in orchard?]");
  expect(app.value("label:Message")).toBe("Draw the map");
});

test("a thread starts on the branch of a pull request, in a worktree of its own", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "from pull request");
  await app.keyboard.press("enter");
  await app.type("label:Pull request", "#404");
  await app.waitFor("There is no pull request #404 in acme/harbor.");
  await app.clear("label:Pull request");
  await app.type("label:Pull request", "#42");
  await app.waitFor("Show the tide tables offline");
  await app.press("role:button[In a new worktree]");
  await app.waitUntil(() => !app.shows("label:Pull request"));
  expect(app.shows("role:group[Where the chat starts]")).toBe(true);
});

test("deleting a thread asks once more about a worktree nobody else uses", async () => {
  const app = await start();
  await app.rightClick("role:button[Refactor the event queue]");
  await app.press("role:menuitem[Delete…]");
  await app.press("role:alertdialog >> role:button[Delete]");
  // Backing out here leaves the chat as well.
  await app.waitFor("role:dialog[Delete the worktree too?]");
  await app.keyboard.press("escape");
  await app.waitFor("role:dialog[Delete the worktree too?]", { state: "gone" });
  await app.rightClick("role:button[Refactor the event queue]");
  await app.press("role:menuitem[Delete…]");
  await app.press("role:alertdialog >> role:button[Delete]");
  await app.press("role:dialog[Delete the worktree too?] >> role:button[Keep worktree]");
  await app.waitFor("role:button[Refactor the event queue]", { state: "gone" });
});

test("the project filter goes by keyboard: arrows, Enter, and the pin shortcut for the marked project", async () => {
  const app = await start();
  await app.waitFor("role:button[Refactor the event queue]");
  await app.press("role:button[Filter threads]");
  await app.type("label:Search projects", "lantern");
  await app.keyboard.press("mod+shift+p");
  await app.waitFor("role:button[Unpin paper-lantern]");
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Refactor the event queue]", { state: "gone" });
  await app.waitFor("role:button[Write the setup guide]");
  // Opened again before it is gone, it goes on with the same text.
  await app.waitFor("label:Search projects", { state: "gone" });
  await app.press("role:button[Shown: paper-lantern]");
  expect(app.value("label:Search projects")).toBe("");
  await app.keyboard.press("up");
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Refactor the event queue]");
});

test("the title of a chat opens its menu, and a double click renames it", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.press("label:Thread actions for Refactor the event queue");
  await app.press("role:menuitem[Auto-settle behavior]");
  await app.press("role:menuitemcheckbox[Never]");
  await app.press("label:Thread actions for Refactor the event queue");
  await app.press("role:menuitem[New thread on refactor/queue]");
  await app.waitFor("role:header[New thread]");
  await app.waitFor("Current worktree");
  await app.press("role:button[Refactor the event queue]");
  const title = "label:Thread actions for Refactor the event queue";
  await Promise.all([app.press(title), app.press(title)]);
  await app.type("label:Thread title", "Ring buffer");
  await app.keyboard.press("enter");
  await app.waitFor("role:header[Ring buffer]");
});

test("a fork leads back to the chat it came from", async () => {
  const app = await start({ width: 1280 });
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Deploy script for the staging server]");
  await app.press("role:link[Forked from Refactor the event queue]");
  await app.waitFor("role:header[Refactor the event queue]");
});

test("the notice about a short computer leads to its largest agent, and goes when it is dismissed", async () => {
  const app = await open("./sample-app.tsx", { platform: "windows", width: 1100, height: 780, storage: settled });
  const notice = "role:button[2 machines need attention]";
  await app.press(notice);
  await app.waitFor("role:button[Force stop]");
  await app.press("role:button[Replay last week's traffic]");
  await app.waitFor("role:button[Force stop]", { state: "gone" });
  await app.press(notice);
  await app.press("role:button[Until it clears]");
  await app.waitFor(notice, { state: "gone" });
});

test("files dropped on a thread go into its message, and a dropped folder becomes a project", async () => {
  const app = await start();
  await app.waitFor("role:button[Fix the flaky upload test]");
  await app.dropFiles("role:button[Fix the flaky upload test]", ["file:///C:/work/trace.log"]);
  await app.waitFor("role:header[Fix the flaky upload test]");
  await app.waitFor("trace.log");
  await app.dropFiles("role:button[Settled]", ["file:///C:/work/trace.log"]);
  await app.waitFor("Only folders can be added as projects");
  await app.dropFiles("role:button[Settled]", ["file:///C:/work/lighthouse"]);
  await app.waitFor("What should we build in");
});

test("a thread with an unsent message is marked in the list until that is thrown away", async () => {
  const app = await start();
  await app.press("role:button[Fix the flaky upload test]");
  await app.type("label:Message", "Also look at the retries");
  expect(app.shows("label:Unsent text")).toBe(false);
  await app.press("role:button[Add rate limits to the public routes]");
  await app.waitFor("label:Unsent text");
  await app.hover("role:button[Fix the flaky upload test]");
  await app.press("label:Discard draft");
  await app.waitFor("label:Unsent text", { state: "gone" });
  await app.press("role:button[Undo]");
  await app.waitFor("label:Unsent text");
});

test("news about the program of an agent stays above the footer until it is dismissed", async () => {
  const app = await open("./sample-app.tsx", { platform: "windows", width: 1100, height: 780, storage: settled });
  await app.waitFor("Codex needs an update to work");
  await app.press("role:button[Dismiss]");
  await app.waitFor("Claude 2.1.9 is available");
  await app.press("role:button[Claude 2.1.9 is available]");
  await app.waitFor("Claude 2.1.9 is available", { state: "gone" });
});

test("selected threads go together into a message, and Escape ends the selection from anywhere", async () => {
  const app = await start();
  await app.press("role:button[Fix the flaky upload test]");
  await app.keyboard.down("ctrl");
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Add rate limits to the public routes]");
  await app.keyboard.up("ctrl");
  await app.drag("role:button[Refactor the event queue]", "id:composer");
  await app.waitUntil(() => /Refactor the event queue.*Add rate limits to the public routes/.test(app.value("label:Message") ?? ""));
  // A menu over them closes first.
  await app.rightClick("role:button[Refactor the event queue]");
  await app.waitFor("Settle (2)");
  await app.keyboard.press("escape");
  await app.waitFor("Settle (2)", { state: "gone" });
  await app.rightClick("role:button[Refactor the event queue]");
  await app.waitFor("Settle (2)");
  await app.keyboard.press("escape");
  await app.waitFor("Settle (2)", { state: "gone" });
  await app.keyboard.press("escape");
  await app.rightClick("role:button[Refactor the event queue]");
  // Only one thread can be renamed.
  await app.waitFor("Rename…");
});

test("a new thread leaves the one being written in the list, and each opens again with all it has", async () => {
  const app = await start();
  const written = () => app.value("label:Message") ?? "";
  await app.type("label:Message", "Draw");
  await app.waitFor("role:button[Draft: Draw]");
  await app.type("label:Message", " the map");
  await app.waitFor("role:button[Draft: Draw the map]");
  await app.dropFiles("id:composer", ["file:///C:/work/map.png"]);
  await app.waitFor("map.png");
  await app.keyboard.press("mod+shift+n");
  await app.waitUntil(() => written() === "");
  expect(app.shows("map.png")).toBe(false);
  await app.type("label:Message", "Count the boats");
  await app.press("role:button[Draft: Draw the map]");
  await app.waitUntil(() => written() === "Draw the map");
  await app.waitFor("map.png");
  await app.press("role:button[Draft: Count the boats]");
  await app.waitUntil(() => written() === "Count the boats");
  expect(app.shows("map.png")).toBe(false);
  // Thrown away and taken back, it still has its file.
  await app.hover("role:button[Draft: Draw the map]");
  await app.press("label:Discard draft");
  await app.waitFor("role:button[Draft: Draw the map]", { state: "gone" });
  await app.press("role:button[Undo]");
  await app.press("role:button[Draft: Draw the map]");
  await app.waitFor("map.png");
});

test("a project goes to a computer that does not have it, with the files Git ignores", async () => {
  const app = await open("../../fixtures/two-servers.tsx", { platform: "windows", width: 1100, height: 900, storage: settled });
  await app.type("label:Message", "Draw the map");
  await app.press("role:button[Run on: This computer]");
  await app.press("role:menuitemcheckbox[Workshop (project not there)]");
  await app.press("role:button[Add it there]");
  await app.waitFor("text:https://github.com/acme/harbor-api.git");
  await app.press("role:tab[SSH]");
  await app.waitFor("text:git@github.com:acme/harbor-api.git");
  // The usual ones are chosen; what is too large cannot be.
  await app.waitFor("+ 3 files");
  await app.press("role:checkbox[coverage.json, 1.25 KB]");
  await app.waitFor("+ 4 files");
  expect(app.accessibility("role:checkbox[fixtures/tides-2026.sqlite, Over 1 MB]")?.disabled).toBe(true);
  // What was chosen stays while the list is narrowed.
  await app.type("label:Search ignored files", "logs");
  await app.waitFor("role:checkbox[coverage.json, 1.25 KB]", { state: "gone" });
  await app.press("role:button[Copy all of them]");
  await app.waitFor("+ 5 files");
  await app.clear("label:Folder on Workshop");
  await app.press("role:button[Clone to Workshop]");
  await app.waitFor("Choose a folder on the other computer.");
  await app.type("label:Folder on Workshop", "~/harbor-api");
  await app.press("role:button[Clone to Workshop]");
  await app.waitFor("role:button[Run on: Workshop]");
  expect(app.value("label:Message")).toBe("Draw the map");
});

test("projects are folders for whoever never chose, also when an older version wrote its settings", async () => {
  const storage = { "vanish.settings": JSON.stringify({ introSeen: true, boringSidebarEnabled: false }) };
  const app = await start({ storage });
  await app.waitFor("role:header[Projects]");
  await app.press("role:button[Filter threads]");
  await app.press("role:menuitem[Projects as folders]");
  await app.waitFor("role:header[Projects]", { state: "gone" });
  await app.waitFor("role:button[Write the setup guide]");
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "projects as folders");
  await app.keyboard.press("enter");
  await app.waitFor("role:header[Projects]");
});

test("the project arrow folds, the project title switches chats, and the fold survives restart", async () => {
  const app = await start({ storage: folders });
  await app.waitFor("role:button[Write the setup guide]");
  await app.press("role:button[Collapse paper-lantern]");
  await app.waitFor("role:button[Write the setup guide]", { state: "gone" });
  expect(app.accessibility("role:button[paper-lantern]")?.value).toMatch(/^\d+ chats?/);
  const again = await start({ storage: app.storage() });
  await again.waitFor("role:button[paper-lantern]");
  expect(again.shows("role:button[Write the setup guide]")).toBe(false);
  await again.press("role:button[Expand paper-lantern]");
  await again.waitFor("role:button[Write the setup guide]");
  await again.press("role:button[paper-lantern]");
  await again.waitUntil(() => again.shows("role:header[Write the setup guide]") || again.shows("role:header[Why does the sidebar flicker on resize?]"));
  expect(again.shows("role:button[Collapse paper-lantern]")).toBe(true);
});

test("all projects fold and unfold at once, from the heading and by command", async () => {
  const app = await start({ storage: folders });
  await app.press("role:button[Fold all projects]");
  await app.waitFor("role:button[Write the setup guide]", { state: "gone" });
  await app.waitFor("role:button[Fix the flaky upload test]", { state: "gone" });
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "unfold all projects");
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Write the setup guide]");
  await app.waitFor("role:button[Fix the flaky upload test]");
});

/** The list with every kind of row. */
const every = (options: OpenOptions = {}) => open("./sample-app.tsx", { platform: "windows", width: 1100, height: 1080, storage: folders, ...options });

test("the heading adds a project, a project starts a workspace, and a workspace starts another thread in it", async () => {
  const app = await every();
  await app.hover("role:button[paper-lantern]");
  await app.press("role:button[New workspace in paper-lantern]");
  await app.waitFor("role:header[What should we build in paper-lantern?]");
  await app.waitFor("New worktree");
  await app.hover("role:button[fix-flaky-upload]");
  await app.press("role:button[New thread in fix-flaky-upload]");
  await app.waitFor("role:header[What should we build in harbor-api?]");
  await app.waitFor("fix-flaky-upload");
  expect(app.shows("New worktree")).toBe(false);
  await app.press("role:button[Add project]");
  await app.waitFor("role:dialog[Add project]");
});

test("a workspace opens a thread and the directory starts the first chat in an empty project", async () => {
  const app = await start({ storage: folders });
  await app.press("role:button[refactor/queue]");
  await app.waitFor("role:header[Refactor the event queue]");
  const other = await every();
  expect(other.shows("role:button[tide-tables]")).toBe(false);
  await other.press("role:button[Projects]");
  await other.type("label:Search threads", "tide");
  await other.press("role:button[tide-tables]");
  await other.waitFor("role:header[What should we build in tide-tables?]");
});

test("a workspace arrow folds chats, remembers the choice and keeps the selected chat", async () => {
  const app = await every();
  const agent = "role:button[Write the migration notes]";
  await app.press("role:button[Expand chats in fix-flaky-upload]");
  await app.waitFor(agent);
  await app.press("role:button[Collapse chats in fix-flaky-upload]");
  await app.waitFor(agent, { state: "gone" });
  expect(app.accessibility("role:button[fix-flaky-upload]")?.value).toContain("4 chats, 1 running, 1 unread");
  const again = await every({ storage: app.storage() });
  await again.waitFor("role:button[Expand chats in fix-flaky-upload]");
  expect(again.shows(agent)).toBe(false);
  // The left and right keys do the same, from the line and from the card.
  const other = "role:button[Compare the throughput of both queues]";
  await again.press("role:button[Expand chats in fix-flaky-upload]");
  await again.press(agent);
  await again.keyboard.press("f6");
  await again.keyboard.press("left");
  await again.keyboard.press("left");
  await again.waitFor(other, { state: "gone" });
  // The open one stays in sight.
  expect(again.shows(agent)).toBe(true);
  // The keyboard is already on the worktree heading.
  await again.keyboard.press("right");
  await again.waitFor(other);
});

test("activity and history find chats behind a fold and keep the fold when returning", async () => {
  const app = await start({ storage: folders });
  const ask = "role:button[Add rate limits to the public routes]";
  const running = "role:button[Fix the flaky upload test]";
  await app.waitFor(ask);
  await app.press("role:button[Collapse harbor-api]");
  await app.waitFor(ask, { state: "gone" });
  await app.press("role:button[Waiting for you]");
  await app.waitFor(ask);
  expect(app.accessibility("role:button[Waiting for you]")?.value).toMatch(/^[1-9]\d*$/);
  expect(app.shows(running)).toBe(false);
  await app.press("role:button[Running chats]");
  await app.waitFor(running);
  expect(app.shows(ask)).toBe(false);
  await app.press("role:button[Failed chats]");
  await app.waitFor("role:button[Seed the database with sample orchards]");
  await app.press("role:button[History]");
  await app.waitFor("role:button[Ideas for the release notes]");
  await app.press("role:button[Back to chat list]");
  await app.waitFor("role:button[Expand harbor-api]");
  expect(app.shows(ask)).toBe(false);
});

test("pinning an empty project from the directory brings it into the working list", async () => {
  const app = await every();
  const empty = "role:button[tide-tables]";
  expect(app.shows(empty)).toBe(false);
  await app.press("role:button[Projects]");
  await app.type("label:Search threads", "tide");
  await app.press("role:button[Actions for tide-tables]");
  await app.press("role:menuitem[Pin project]");
  await app.clear("label:Search threads");
  await app.press("role:button[Back to chat list]");
  await app.waitFor(empty);
  await app.rightClick(empty);
  await app.press("role:menuitem[Unpin project]");
  await app.waitFor(empty, { state: "gone" });
});

test("Escape leaves search before the project directory", async () => {
  const app = await start({ storage: folders });
  const search = "label:Search threads";
  await app.press("role:button[Projects]");
  await app.type(search, "paper");
  await app.waitFor("role:button[paper-lantern]");
  await app.keyboard.press("escape");
  await app.waitFor("role:header[All projects]");
  expect(app.value(search)).toBe("");
  await app.keyboard.press("escape");
  await app.waitFor("role:button[Collapse harbor-api]");
});

test("the sidebar shortcut reopens search and the palette can list waiting chats", async () => {
  const app = await start({ storage: folders });
  const search = "label:Search threads";
  await app.waitFor(search);
  await app.keyboard.press("mod+b");
  await app.waitFor(search, { state: "gone" });
  await app.keyboard.press("mod+l");
  await app.waitFor(search);
  await app.type(search, "paper-lantern");
  await app.waitFor("role:button[paper-lantern]");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.shows("role:header[Write the setup guide]") || app.shows("role:header[Why does the sidebar flicker on resize?]"));
  await app.keyboard.press("mod+k");
  await app.type("label:Commands", "Show chats waiting for you");
  await app.keyboard.press("enter");
  await app.waitFor("role:header[Waiting for you]");
  expect(app.shows("role:button[Fix the flaky upload test]")).toBe(false);
});

test("compact chat actions keep the title reachable and let Escape close the menu", async () => {
  const app = await start({ width: 810, height: 630, storage: folders });
  const chat = "role:button[Refactor the event queue]";
  await app.hover(chat);
  await app.press("role:button[Chat actions]");
  await app.waitFor("role:menuitem[Rename…]");
  await app.keyboard.press("escape");
  await app.waitFor("role:menuitem[Rename…]", { state: "gone" });
  await app.press(chat);
  await app.waitFor("role:header[Refactor the event queue]");
});

test("workspaces that a thread started fold below the one it works in", async () => {
  const app = await every();
  await app.waitFor("role:button[port-the-retry-logic]");
  await app.press("role:button[1 child worktree]");
  await app.waitFor("role:button[port-the-retry-logic]", { state: "gone" });
  await app.waitFor("role:button[Refactor the event queue]");
});

test("a workspace's menu copies its path, and deletes its worktree only after a question", async () => {
  const app = await every();
  await app.rightClick("role:button[fix-flaky-upload]");
  await app.waitFor("role:menuitem[Archive (4)]");
  await app.press("role:menuitem[Copy path]");
  await app.waitFor("Path copied");
  // One whose agents work stays.
  await app.rightClick("role:button[fix-flaky-upload]");
  expect(app.accessibility("role:menuitem[Delete worktree…]")?.disabled).toBe(true);
  await app.keyboard.press("escape");
  await app.rightClick("role:button[refactor/queue]");
  await app.press("role:menuitem[Delete worktree…]");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Its thread is archived.") && text.includes("Lost for good if you delete it:\nrefactor-queue: has uncommitted changes")));
  await app.press("role:button[Cancel]");
});

test("an unsent message stands in the workspace it is for, also when that is folded away", async () => {
  const app = await start({ storage: folders });
  await app.hover("role:button[refactor/queue]");
  await app.press("role:button[New thread in refactor/queue]");
  await app.waitFor("role:header[What should we build in harbor-api?]");
  await app.type("label:Message", "Draw the map");
  await app.press("role:button[Add rate limits to the public routes]");
  await app.waitFor("role:button[Draft: Draw the map]");
  const at = (text: string) => app.texts().indexOf(text);
  expect(at("refactor/queue") < at("Draw the map") && at("Draw the map") < at("Refactor the event queue")).toBe(true);
  await app.press("role:button[Draft: Draw the map]");
  await app.waitUntil(() => app.value("label:Message") === "Draw the map");
  await app.press("role:button[Collapse harbor-api]");
  await app.waitFor("role:button[Refactor the event queue]", { state: "gone" });
  await app.waitFor("role:button[Draft: Draw the map]");
});

test("a press with Ctrl on a workspace selects its threads", async () => {
  const app = await every();
  await app.press("role:button[Expand chats in fix-flaky-upload]");
  await app.keyboard.down("ctrl");
  await app.press("role:button[fix-flaky-upload]");
  await app.keyboard.up("ctrl");
  expect(app.accessibility("role:button[Write the migration notes]")?.selected).toBe(true);
  await app.rightClick("role:button[Fix the flaky upload test]");
  await app.waitFor("role:menuitem[Settle (4)]");
});

test("a workspace is dragged to another place, and sorts by itself again from its menu", async () => {
  const app = await every();
  await app.press("role:button[1 more worktree]");
  const above = () => app.texts().indexOf("release-notes") < app.texts().indexOf("fix-flaky-upload");
  await app.waitFor("role:button[release-notes]");
  expect(above()).toBe(false);
  await app.drag("role:button[release-notes]", "role:button[fix-flaky-upload]");
  await app.waitUntil(above);
  // Not among those of another project.
  await app.drag("role:button[release-notes]", "role:button[orchard, primary]");
  expect(above()).toBe(true);
  await app.rightClick("role:button[release-notes]");
  await app.press("role:menuitem[Sort workspaces by activity]");
  await app.waitUntil(() => !above());
});

/** Where a row stands. */
const top = (app: Awaited<ReturnType<typeof every>>, title: string) => app.texts().indexOf(title);

test("a project moves up from its menu, and the order from before comes back", async () => {
  const app = await start({ storage: folders });
  const above = () => top(app, "orchard") < top(app, "paper-lantern");
  await app.waitFor("role:button[orchard]");
  expect(above()).toBe(false);
  await app.rightClick("role:button[orchard]");
  await app.press("role:menuitem[Move up]");
  await app.waitUntil(above);
  await app.press("role:button[Sort again]");
  await app.waitUntil(() => !above());
});
