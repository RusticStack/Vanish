import { expect, open, test } from "nsh/test";

const shown = (name: string) => open("./samples/now.tsx", { platform: "windows", width: 800, height: 600, storage: { case: name } });

test("chats below this one that wait for the user are named", async () => {
  const app = await shown("needs");
  await app.waitFor("2 subagents need you");
  expect(app.shows("role:button[Check the limits]")).toBe(true);
  expect(app.shows("role:button[Read the routes]")).toBe(true);
  expect(app.shows("role:button[Open approval]")).toBe(true);
});

test("a stop that is not answered can be forced", async () => {
  const quiet = await shown("stopping");
  await quiet.waitFor("Stopping");
  expect(quiet.shows("role:button[Force stop]")).toBe(false);
  const app = await shown("stuck");
  await app.waitFor("Agent not responding to Stop");
  await app.press("role:button[Force stop]");
  await app.waitFor("force r");
  await app.waitFor("Agent not responding to Stop", { state: "gone" });
});

test("work in the background unfolds and stops", async () => {
  const app = await shown("background");
  await app.waitFor("Waiting on 1 subagent and 1 command");
  await app.press("role:button[Show background work]");
  await app.waitFor("Open approval");
  await app.waitFor("text:/Listening on 3000/");
  await app.press("role:button[Hide background work]");
  await app.waitFor("Open approval", { state: "gone" });
  await app.press("role:button[Stop]");
  await app.waitFor("Waiting on 1 subagent and 1 command", { state: "gone" });
});

test("one task without output has nothing to unfold", async () => {
  const app = await shown("one");
  await app.waitFor("Running a command");
  expect(app.shows("role:button[Show background work]")).toBe(false);
});

test("a snoozed, settled or woken chat says so and can be taken back", async () => {
  for (const [name, line, action] of [
    ["snoozed", "Snoozed, 3h left", "Wake now"],
    ["settled", "Settled 2h ago", "Un-settle"],
    ["woke", "Woke from snooze", "Dismiss"],
  ] as const) {
    const app = await shown(name);
    await app.waitFor(line);
    await app.press(`role:button[${action}]`);
    await app.waitFor(line, { state: "gone" });
    await app.waitFor("resume");
  }
});

test("a sync that fails can be tried again", async () => {
  const app = await shown("behind");
  await app.waitFor("Could not sync messages");
  await app.press("role:button[Retry]");
  await app.waitFor("Could not sync messages", { state: "gone" });
});
