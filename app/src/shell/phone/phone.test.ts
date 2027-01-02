import { expect, open, test, type App } from "nsh/test";

const size = { width: 412, height: 915, safeArea: { top: 32, bottom: 24, left: 0, right: 0 } };
const start = (settings = {}, more = {}) => open("./chat-app.tsx", { platform: "windows", ...size, ...more, host: {}, storage: { "vanish.settings": JSON.stringify({ introSeen: true, ...settings }) } });
const message = "id:message";

async function openChat(app: App, title: string) {
  await app.press(`role:button[${title}]`);
  await app.waitFor(`role:header[${title}]`);
  await app.waitFor(message);
}
const sent = (app: App) =>
  (JSON.parse(app.storage()["fixture.composer.sent"] ?? "[]") as { command: string; value: { id: string; text: string; runtimeMode: string; interactionMode: string; wasAway: boolean; freshContext: boolean } }[]).filter((entry) => entry.command === "send").map((entry) => entry.value);

test("a phone can queue a workflow save, then discard it offline", async () => {
  const app = await start({}, { clock: {} });
  await app.waitFor("role:tab[Workflows]");
  await app.press("role:tab[Workflows]");
  await app.press("role:button[Definitions]");
  await app.waitFor("role:button[release.yaml]");
  await app.press("role:button[release.yaml]");
  await app.waitFor("id:workflow-file");
  await app.host.send("workflow-connection", "offline");
  await app.type("id:workflow-file", "# keep on this phone\n");
  await app.press("role:button[Save]");
  await app.waitFor("role:button[Queued]");
  expect(app.storage()["vanish.workflow-drafts"]).toContain("keep on this phone");
  await app.press("role:button[File actions]");
  await app.press("role:menuitem[Discard changes]");
  await app.waitUntil(() => !app.value("id:workflow-file")?.includes("keep on this phone"));
  expect(app.storage()["vanish.workflow-drafts"]).toBe(undefined);
  await app.host.send("workflow-connection", "online");
  await app.waitUntil(() => app.storage()["fixture.workflow.refreshed"] === "yes");
  expect(app.storage()["fixture.workflow.saved"]).toBe(undefined);
});

test("a phone can review remotes and decline a download in the thread menu", async () => {
  const app = await start();
  await app.host.send("git", { homes: "own" });
  await openChat(app, "Refactor the event queue");
  await app.press("label:Refactor the event queue. Actions");
  await app.press("role:menuitem[Git remotes and large files]");
  await app.waitFor("role:button[Keep feature/billing locally]");
  await app.press("role:button[Download large files]");
  await app.waitFor("role:button[Download once]");
  await app.press("role:button[Cancel]");
  await app.press("role:button[Done]");
  await app.waitFor("id:git-remotes", { state: "gone" });
  await app.waitFor(message);
});

test("a message written while the computer is away goes out once it is back", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.host.send("composer", { thread: "queue", set: { connected: false } });
  await app.type(message, "from the train");
  await app.press("Send");
  await app.waitFor("Sent once your computer is back");
  await app.press("label:Go back");
  await app.waitFor("label:New chat");
  expect(sent(app).length).toBe(0);
  // Another device changes the chat meanwhile: the message keeps what it was sent with.
  await app.host.send("composer", { thread: "queue", set: { runtimeMode: "approval-required", interactionMode: "plan", connected: true } });
  await app.waitUntil(() => sent(app).length === 1);
  const { text, runtimeMode, interactionMode, wasAway } = sent(app)[0]!;
  expect([text, runtimeMode, interactionMode, wasAway]).toEqual(["from the train", "full-access", "default", true]);
  await app.waitFor("Message sent");
  await app.press("Open");
  await app.waitFor("role:header[Refactor the event queue]");
  expect(app.value(message)).toBe("");
  expect(app.shows("Sent once your computer is back")).toBe(false);
});

test("an older offline queue keeps the text for review without sending it", async () => {
  const target = { chat: { server: "local", thread: "queue" }, server: "local", projectId: null };
  const item = { key: "local/queue", target, id: "older", contents: JSON.stringify(["Review this first", [], []]) };
  const app = await open("./chat-app.tsx", { platform: "windows", ...size, host: {}, storage: {
    "vanish.settings": JSON.stringify({ introSeen: true }),
    "vanish.send-later": JSON.stringify({ list: [item] }),
  } });
  await app.waitFor("Check the recovered draft before sending it again");
  await openChat(app, "Refactor the event queue");
  expect(app.value(message)).toBe("Review this first");
  expect(sent(app).length).toBe(0);
});

test("a message whose answer got lost is sent again as the same one", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.host.send("composer", { thread: "queue", fail: "The connection dropped before this finished.", away: true });
  await app.type(message, "into the tunnel");
  await app.press("Send");
  await app.waitFor("Sent once your computer is back");
  expect(app.shows("Message not sent")).toBe(false);
  await app.host.send("composer", { thread: "queue", set: { connected: true } });
  await app.waitUntil(() => sent(app).length === 2);
  await app.waitUntil(() => !app.shows("Sent once your computer is back"));
  expect(sent(app)[1]).toEqual({ ...sent(app)[0]!, wasAway: true });
  expect(app.value(message)).toBe("");
});

test("a replacement file with the same name and size needs a fresh send", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  const file = (preparedId: string) => ({
    id: "slot", preparedId, name: "notes.txt", sizeBytes: 123, kind: "file", preview: null, text: false,
    state: "ready", progress: null, problem: null,
  });
  await app.host.send("composer", { thread: "queue", set: { connected: false, attachments: [file("original")] } });
  await app.type(message, "Please check this file");
  await app.press("Send");
  await app.waitFor("Sent once your computer is back");
  await app.host.send("composer", { thread: "queue", set: { attachments: [file("replacement")] } });
  await app.host.send("composer", { thread: "queue", set: { connected: true } });
  await app.waitFor("Check the changed draft before sending it again");
  expect(sent(app).length).toBe(0);
  expect(app.value(message)).toBe("Please check this file");
});

test("a fresh message queued during attachment preparation keeps the file and intent", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.host.send("composer", { thread: "queue", set: { connected: false } });
  await app.type(message, "/clear");
  await app.press("Send");
  await app.waitFor("Your next message starts a fresh session");
  const file = { id: "slot", name: "notes.txt", kind: "file", preview: null, text: false, progress: null, problem: null };
  await app.host.send("composer", { thread: "queue", set: { attachments: [{ ...file, state: "preparing", preparedId: null, sizeBytes: 0 }] } });
  await app.type(message, "from a fresh session");
  await app.press("Send");
  await app.waitFor("Sent once your computer is back");
  expect(app.storage()["vanish.send-later"]!.includes("from a fresh session")).toBe(false);
  const queued = JSON.parse(app.storage()["vanish.send-later"]!).list[0].id;
  const again = await open("./chat-app.tsx", { platform: "windows", ...size, host: {}, storage: app.storage() });
  await openChat(again, "Refactor the event queue");
  await again.waitFor("Your next message starts a fresh session");
  await again.waitFor("Sent once your computer is back");
  await again.host.send("composer", { thread: "queue", set: { connected: true } });
  expect(sent(again).length).toBe(0);
  await again.host.send("composer", { thread: "queue", set: { attachments: [{ ...file, id: "new handle", state: "ready", preparedId: "slot", sizeBytes: 123 }] } });
  await again.waitUntil(() => sent(again).length === 1 && !again.shows("Sent once your computer is back"));
  expect(sent(again).map(({ id, text, freshContext }) => [id, text, freshContext])).toEqual([[queued, "from a fresh session", true]]);
  expect(again.value(message)).toBe("");
});

test("keeping the session cancels the offline fresh send across a restart", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.host.send("composer", { thread: "queue", set: { connected: false } });
  await app.type(message, "/clear");
  await app.press("Send");
  await app.waitFor("Your next message starts a fresh session");
  await app.type(message, "Keep working here");
  await app.press("Send");
  await app.waitFor("Sent once your computer is back");
  await app.press("Keep the session");
  await app.waitUntil(() => app.storage()["vanish.send-later"] === JSON.stringify({ list: [] }));
  const again = await open("./chat-app.tsx", { platform: "windows", ...size, host: {}, storage: app.storage() });
  await openChat(again, "Refactor the event queue");
  await again.waitUntil(() => again.value(message) === "Keep working here");
  await again.host.send("composer", { thread: "queue", set: { connected: true } });
  await again.press("Send");
  await again.waitUntil(() => sent(again).length === 1);
  expect(sent(again)[0]!.freshContext).toBe(false);
});

test("an offline refusal is never queued as a chat message", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.host.send("composer", { thread: "queue", ask: "command", set: { connected: false } });
  await app.waitFor("id:request");
  await app.type(message, "Please wait for review");
  await app.waitFor("label:Decline with this reason");
  await app.keyboard.press("enter");
  await app.waitFor("Not connected: request not declined");
  await app.host.send("composer", { thread: "queue", set: { connected: true } });
  await app.waitFor("label:Decline with this reason");
  expect(app.value(message)).toBe("Please wait for review");
  expect(app.storage()["vanish.send-later"]).toBe(undefined);
  expect(sent(app).length).toBe(0);
});

test("typing on takes a waiting message back", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.host.send("composer", { thread: "queue", set: { connected: false } });
  await app.type(message, "from the train");
  await app.press("Send");
  await app.waitFor("Sent once your computer is back");
  await app.type(message, ", or not");
  await app.waitUntil(() => !app.shows("Sent once your computer is back"));
  await app.host.send("composer", { thread: "queue", set: { connected: true } });
  await app.wait(300);
  expect(sent(app).length).toBe(0);
});

test("what another app shares goes into the chat that is chosen", async () => {
  const app = await start();
  await app.waitFor("label:New chat");
  await app.host.send("shared", { text: "https://example.com/post", paths: ["/cache/shared/holiday.jpg"] });
  await app.waitFor("Choose a chat");
  await app.waitFor("holiday.jpg");
  await openChat(app, "Refactor the event queue");
  await app.waitUntil(() => app.value(message) === "https://example.com/post");
  await app.waitFor("holiday.jpg");
  await app.press("label:Go back");
  await app.waitFor("label:New chat");
  expect(app.shows("Choose a chat")).toBe(false);
});

test("a narrow phone returns through the picked search result and history after release", async () => {
  const app = await start({}, { width: 320, height: 680 });
  const search = "label:Search chats";
  await app.press("role:button[History]");
  await app.waitFor("role:header[Chat history]");
  await app.type(search, "setup");
  await app.waitFor("role:button[Write the setup guide]");
  await openChat(app, "Write the setup guide");
  await app.type(message, "Keep this question");
  await app.host.send("composer", { thread: "docs", set: { agent: {
    title: "Finished", detail: "Session idle", tone: "finished",
    explanation: "Studio PC · Your draft stays here.", releaseAfterRun: "answer",
  } } });
  await app.press("label:Finished · Session idle. Agent session details");
  await app.waitFor("label:Agent session");
  await app.press("role:button[Release session]");
  await app.waitFor("label:Finished · Session released. Agent session details");
  await app.waitFor("label:Agent session", { state: "gone" });
  expect(app.value(message)).toBe("Keep this question");
  await app.press("label:Go back");
  await app.waitFor(search);
  expect(app.value(search)).toBe("setup");
  expect(app.accessibility("role:button[Write the setup guide]")?.selected).toBe(true);
  await app.back();
  await app.waitFor("role:header[Chat history]");
  await app.back();
  await app.waitFor("role:header[Chat history]", { state: "gone" });
  await app.waitFor("role:button[Collapse harbor-api]");
});

test("several chats are selected and settled at once", async () => {
  const app = await start();
  // The finger's long press on a phone.
  await app.rightClick("role:button[Refactor the event queue]");
  await app.press("Select");
  await app.waitFor("role:header[1 selected]");
  // The menu fades out over the list.
  await app.waitUntil(() => !app.shows("Archive"));
  await app.press("role:button[Fix the flaky upload test]");
  await app.waitFor("role:header[2 selected]");
  await app.press("label:Settle them");
  await app.waitFor("Settled 2,");
  await app.waitFor("role:header[Vanish]");
  await app.press("role:button[Write the setup guide]");
  await app.waitFor("role:header[Write the setup guide]");
});

test("a swipe does what the settings say", async () => {
  const app = await start({ swipeLeft: "none", swipeRight: "settle" });
  const row = "role:button[Write the setup guide]";
  await app.drag(row, { x: -260, y: 0 });
  await app.wait(400);
  expect(app.shows(row)).toBe(true);
  await app.drag(row, { x: 260, y: 0 });
  await app.waitUntil(() => !app.shows(row));
});

test("a photo of the camera is attached", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.press("label:Attach");
  await app.press("Camera");
  await app.waitFor("photo.jpg");
});

test("a notification opens its chat on the list, and back leads through what was opened on it", async () => {
  const app = await start();
  await openChat(app, "Write the setup guide");
  await app.press("label:Files");
  await app.waitFor("role:header[Files]");
  await app.openWithUrl("vanish://thread/local/queue");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.press("label:Terminal");
  await app.waitFor("role:header[Terminal]");
  await app.back();
  await app.waitFor("role:header[Refactor the event queue]");
  await app.back();
  await app.waitFor("role:header[Vanish]");
});

test("a chat nobody looks at for long is let go, and is back with the app", async () => {
  const app = await start({}, { clock: {} });
  await openChat(app, "Refactor the event queue");
  await app.waitFor("id:chat-rows");
  await app.type(message, "half a thought");
  await app.setLifecycle("background");
  await app.clock!.fastForward(4 * 60_000);
  expect(app.shows("id:chat-rows")).toBe(true);
  await app.clock!.fastForward(2 * 60_000);
  expect(app.shows("id:chat-rows")).toBe(false);
  await app.setLifecycle("active");
  await app.waitFor("id:chat-rows");
  expect(app.value(message)).toBe("half a thought");
});

test("the menu of the app's icon starts a new chat", async () => {
  const app = await start();
  await openChat(app, "Write the setup guide");
  await app.openWithUrl("vanish://new");
  await app.waitFor("What should we build in");
  await app.back();
  await app.waitFor("role:header[Vanish]");
});
