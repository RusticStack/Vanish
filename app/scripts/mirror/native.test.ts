// The Windows host with the real crate and invented chats. Run with screens-test.mjs --native.
import { expect, open, test } from "nsh/test";

test("a cold list opens a long chat, then files and what was attached are chips in the text", async () => {
  const start = Date.now();
  const app = await open("../../App.tsx", {
    width: 1280,
    height: 800,
    storage: {
      "vanish.settings": JSON.stringify({ introSeen: true, threadPanelOpen: false }),
      "vanish.sidebar": JSON.stringify({ settledOpen: true }),
    },
  });
  await app.waitFor("role:button[Write the setup guide]");
  const listed = Date.now();
  await app.press("role:button[Write the setup guide]");
  await app.waitFor("Go on with part 698.");
  console.log(`Cold list ${listed - start} ms, opening 700 turns ${Date.now() - listed} ms`);
  expect(app.shows("Go on with part 1.")).toBe(false);
  await app.screenshot(".nsh/test/native-chat.png");

  await app.press("role:button[Add rate limits to the public routes]");
  await app.waitFor("role:header[Add rate limits to the public routes]");
  await app.waitFor("Usage limit reached.");
  // The title menu only offers Find once the conversation has registered the command.
  await app.press("label:Thread actions for Add rate limits to the public routes");
  const find = "role:menuitem[Find in thread]";
  await app.waitFor(find);
  await app.keyboard.press("escape");
  await app.waitFor(find, { state: "gone" });
  const search = "role:search[Find in thread]";
  await app.keyboard.press("ctrl+f");
  await app.waitFor(search);
  await app.type(search, "an old excerpt");
  await app.waitFor("1/1");
  const excerpt = "role:button[Terminal excerpt, Terminal 1 lines 3 to 5. Show details]";
  await app.waitFor(excerpt);
  await app.keyboard.press("escape");
  await app.waitFor(search, { state: "gone" });
  await app.press(excerpt);
  await app.waitFor("Lines 3–5");
  await app.screenshot(".nsh/test/native-excerpt.png");
  await app.keyboard.press("escape");
  await app.waitFor("Lines 3–5", { state: "gone" });
  expect(app.shows("label:Unavailable context, an old excerpt")).toBe(true);
  await app.press("role:link[Open queue.rs]");
  await app.waitFor("role:tab[queue.rs]");
}, 60_000);

test("a search reply left outstanding by a chat switch cannot replace the new match", async () => {
  const app = await open("./pending-search.tsx", { width: 800, height: 480 });
  const field = "role:search[Find in thread]";
  await app.type(field, "slider");
  await app.waitFor("2 matches held");
  await app.press("role:button[Switch chat]");
  await app.waitFor("Write the setup guide");
  await app.type(field, "part 1.");
  await app.waitFor("1/1");
  await app.waitFor("Match for part 1.");
  await app.press("role:button[Deliver reply]");
  await app.waitFor("Reply delivered");
  expect(app.shows("Match for part 1.")).toBe(true);
  expect(app.shows("Match for slider")).toBe(false);
});

test("a long editable message preserves a chip boundary and continues a list", async () => {
  const app = await open("../../App.tsx", {
    width: 1280, height: 800, storage: { "vanish.settings": JSON.stringify({ introSeen: true }) },
  });
  const chat = "role:button[Refactor the event queue]";
  await app.waitFor(chat);
  await app.press(chat);
  await app.waitFor("id:message");
  const prefix = "🧭 one line\n".repeat(200) + "- note ";
  await app.paste("id:message", { text: prefix + "[𝛃](./x)" });
  await app.keyboard.press("backspace");
  expect(app.value("id:message")).toBe(prefix);
  await app.keyboard.press("shift+enter");
  expect(app.value("id:message")).toBe(prefix + "\n- ");
  await app.screenshot(".nsh/test/native-draft.png");
});

test("the maintenance page has a switch for protecting a busy computer", async () => {
  const app = await open("../../Scenario.tsx", {
    width: 1280, height: 800, storage: { scenario: JSON.stringify({ page: "maintenance" }), "vanish.settings": JSON.stringify({ introSeen: true, firstRunPending: false }) },
  });
  await app.waitFor("role:switch[Protect this PC]");
  await app.press("role:switch[Protect this PC]");
  await app.waitFor("label:Reset Protect this PC");
  await app.screenshot(".nsh/test/native-settings.png");
});

test("source control lists GitHub and both Gitea instances", async () => {
  const app = await open("../../Scenario.tsx", {
    width: 1280, height: 800, storage: {
      scenario: JSON.stringify({ page: "source-control" }),
      "vanish.settings": JSON.stringify({ introSeen: true, firstRunPending: false }),
    },
  });
  await app.waitFor("Signed in as lin");
  expect(app.shows("Signed in as octocat")).toBe(true);
  expect(app.shows("Signed in as ada")).toBe(true);
  expect(app.shows("text:gt auth login --host https://forge.example.org:3443/Team")).toBe(true);
  await app.screenshot(".nsh/test/native-source-control.png");
});

test("a missing worker can be retried on an already connected computer", async () => {
  const app = await open("../../Scenario.tsx", {
    width: 1280, height: 800, storage: {
      scenario: JSON.stringify({ page: "connections", connections: "worker" }),
      "vanish.settings": JSON.stringify({ introSeen: true, firstRunPending: false }),
    },
  });
  await app.waitFor("Connected. Claude setup failed. Choose Try now in the menu to retry.");
  await app.press("role:button[More for build]");
  await app.waitFor("role:menuitem[Try now]");
  await app.screenshot(".nsh/test/native-worker.png");
  await app.press("role:menuitem[Try now]");
  await app.waitFor("Connected · ada@build.harbor.example:2222");
});

test("the shortcut reviews a mirror and a third-party LFS destination in the active checkout", async () => {
  const app = await open("../../App.tsx", {
    width: 1280, height: 880, host: {},
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, threadPanelOpen: true }) },
  });
  const chat = "role:button[Refactor the event queue]";
  await app.waitFor(chat);
  await app.host.send("git", { homes: "own", upload: "https://assets.harbor.test/harbor-api/info/lfs" });
  await app.press(chat);
  await app.waitFor("label:Git remotes and large files");
  await app.screenshot(".nsh/test/native-remotes-row.png");
  await app.keyboard.press("ctrl+alt+g");
  await app.waitFor("role:button[Keep feature/billing locally]");
  expect(app.shows("Mirror has commits of its own")).toBe(true);
  await app.screenshot(".nsh/test/native-remotes.png");
  await app.press("role:button[Download large files]");
  await app.waitFor("role:button[Download once]");
  await app.screenshot(".nsh/test/native-download.png");
  await app.press("role:button[Cancel]");
  await app.press("role:button[Done]");
  await app.waitFor("id:git-remotes", { state: "gone" });
  await app.press("role:button[Write the setup guide]");
  await app.waitFor("role:button[Push]");
  await app.press("role:button[Push]");
  await app.press("role:button[Push to main]");
  await app.waitFor("role:button[Allow this push]");
  await app.screenshot(".nsh/test/native-upload.png");
  await app.press("role:button[Cancel]");
  await app.waitFor("id:git-upload", { state: "gone" });
});

test("the phone layout keeps mirror recovery and one-use download approval reachable", async () => {
  const app = await open("../../src/shell/phone/chat-app.tsx", {
    width: 412, height: 840, host: {},
    storage: { "vanish.settings": JSON.stringify({ introSeen: true }) },
  });
  const chat = "role:button[Refactor the event queue]";
  await app.waitFor(chat);
  await app.host.send("git", { homes: "own" });
  await app.press(chat);
  await app.waitFor("id:message");
  await app.press("label:Refactor the event queue. Actions");
  await app.press("role:menuitem[Git remotes and large files]");
  await app.waitFor("role:button[Keep feature/billing locally]");
  await app.screenshot(".nsh/test/native-phone-remotes.png");
  await app.press("role:button[Download large files]");
  await app.waitFor("role:button[Download once]");
  await app.screenshot(".nsh/test/native-phone-download.png");
  await app.press("role:button[Cancel]");
  await app.press("role:button[Done]");
  await app.waitFor("id:git-remotes", { state: "gone" });
  await app.waitFor("id:message");
});

test("finding a match in a folded file opens the correct side", async () => {
  const app = await open("../../App.tsx", {
    width: 1280, height: 800, storage: { "vanish.settings": JSON.stringify({ introSeen: true, rightPanelWidth: 640 }) },
  });
  const chat = "role:button[Refactor the event queue]";
  await app.waitFor(chat);
  await app.press(chat);
  await app.keyboard.press("ctrl+d");
  await app.waitFor("label:Expand src/queue/worker.ts");
  await app.press("label:Copy file path >> nth=0");
  await app.screenshot(".nsh/test/native-folded.png");
  await app.keyboard.press("ctrl+f");
  await app.waitFor("label:Find");
  await app.type("label:Find", "MAX_ATTEMPTS");
  await app.waitFor("3 results");
  await app.keyboard.press("enter");
  await app.waitFor("1 of 3");
  await app.waitFor("label:Collapse src/queue/retry.ts");
  await app.screenshot(".nsh/test/native-diff.png");
});

test("reviewing a move shows the exact project, account and included files before stopping", async () => {
  const app = await open("../../App.tsx", {
    width: 1100, height: 780, storage: { "vanish.settings": JSON.stringify({ introSeen: true, sidebarProjectFolders: false }) },
  });
  const row = "role:button[Fix the flaky upload test]";
  await app.waitFor(row);
  await app.rightClick(row);
  await app.press("role:menuitem[Move after this turn…]");
  await app.press("Laptop");
  await app.waitFor("label:Destination account");
  await app.press("label:Destination account");
  await app.press("Dev · work");
  await app.waitFor("Dev · work · example");
  await app.type("label:Continuation note", "Finish the Windows check");
  await app.screenshot(".nsh/test/native-move.png");
  await app.press("role:button[Review files]");
  await app.waitFor("Ignored files stay here. Large files may need a separate download.");
  await app.screenshot(".nsh/test/native-review.png");
  await app.press("role:button[Done]");
  await app.press("role:button[Cancel]");
});

test("a resource warning offers the open chat even when it has no individual usage reading", async () => {
  const app = await open("../../src/features/sidebar/sample-app.tsx", {
    width: 1100, height: 780, storage: { "vanish.settings": JSON.stringify({ introSeen: true, sidebarProjectFolders: false }) },
  });
  const row = "role:button[Refactor the event queue]";
  await app.waitFor(row);
  await app.press(row);
  await app.press("role:button[2 machines need attention]");
  await app.waitFor("Move this chat to another machine…");
  await app.screenshot(".nsh/test/native-pressure.png");
});
