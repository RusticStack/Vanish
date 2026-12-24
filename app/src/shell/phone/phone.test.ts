import { expect, open, test, type App } from "nsh/test";

const size = { width: 412, height: 915, safeArea: { top: 32, bottom: 24, left: 0, right: 0 } };
const start = (settings = {}) => open("./chat-app.tsx", { platform: "windows", ...size, host: {}, storage: { "vanish.settings": JSON.stringify({ introSeen: true, ...settings }) } });
const message = "id:message";

async function openChat(app: App, title: string) {
  await app.press(`role:button[${title}]`);
  await app.waitFor(`role:header[${title}]`);
  await app.waitFor(message);
}
const sent = (app: App) =>
  (JSON.parse(app.storage()["fixture.composer.sent"] ?? "[]") as { command: string; value: { text: string } }[]).filter((entry) => entry.command === "send").map((entry) => entry.value.text);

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
  await app.host.send("composer", { thread: "queue", set: { connected: true } });
  await app.waitUntil(() => sent(app).length === 1);
  expect(sent(app)[0]).toBe("from the train");
  await app.waitFor("Message sent");
  await app.press("Open");
  await app.waitFor("role:header[Refactor the event queue]");
  expect(app.value(message)).toBe("");
  expect(app.shows("Sent once your computer is back")).toBe(false);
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
