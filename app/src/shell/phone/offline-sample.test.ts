import { expect, open, test } from "nsh/test";

const start = (sample: boolean) => open("./first-app.tsx", {
  platform: "windows", width: 412, height: 915,
  host: { params: { sample } },
});

test("the sample opens separately and leaves the address being entered alone", async () => {
  const phone = await start(false);
  await phone.type("id:computer", "work-laptop");
  await phone.press("role:button[Try a sample workspace]");
  expect(phone.storage()["fixture.sample"]).toBe("open");
  expect(phone.value("id:computer")).toBe("work-laptop");
  expect(phone.shows("Turn on notifications")).toBe(false);

  const sample = await start(true);
  await sample.waitFor("Offline sample");
  await sample.press("role:button[Exit sample]");
  expect(sample.storage()["fixture.sample"]).toBe("exit");
});

test("practice messages stay in their sample chat without a computer or a command log", async () => {
  const app = await start(true);
  const chat = "role:button[Refactor the event queue]";
  await app.press(chat);
  await app.waitFor("id:message");
  await app.type("id:message", "Try this in the sample");
  await app.press("Send");
  await app.waitFor("This is a sample reply. Your message stayed on this phone.");
  await app.press("label:Go back");
  await app.press(chat);
  await app.waitFor("Try this in the sample");
  expect(app.storage()["fixture.composer.sent"]).toBe(undefined);
  expect(app.storage()["vanish.launcher"]).toBe(undefined);
  expect(app.storage()["fixture.sample"]).toBe(undefined);
});

test("the two practice approvals work without starting a command", async () => {
  const app = await start(true);
  await app.press("role:button[Add rate limits to the public routes]");
  await app.waitFor("Allow once");
  await app.press("Allow once");
  await app.waitFor("File change approval");
  await app.press("Allow once");
  await app.waitFor("Allow once", { state: "gone" });
  expect(app.storage()["fixture.composer.sent"]).toBe(undefined);
});

test("a new practice chat gets its own title, history and reply", async () => {
  const app = await start(true);
  await app.press("label:New chat");
  await app.waitFor("id:message");
  await app.type("id:message", "Check my first local change");
  await app.press("Send");
  await app.waitFor("This is a sample reply. Your message stayed on this phone.");
  await app.press("label:Go back");
  await app.waitFor("role:button[Check my first local change]");
  expect(app.storage()["fixture.composer.sent"]).toBe(undefined);
});

test("sample settings keep real computers and notification permissions out of the example", async () => {
  const app = await start(true);
  await app.press("role:tab[Settings]");
  await app.press("role:button[Computers]");
  await app.waitFor("These projects and chats are examples. Exit the sample to connect your computer over Tailscale.");
  expect(app.shows("Add a computer")).toBe(false);
  await app.press("label:Go back");
  await app.press("role:button[Notifications]");
  await app.waitFor("The sample stays on this phone. Connect a computer to get notifications when an agent needs you.");
  expect(app.shows("Notifications while the app is closed")).toBe(false);
});
