import { open, test } from "nsh/test";

const settled = { "vanish.settings": JSON.stringify({ introSeen: true, threadPanelOpen: false }) };

test("a subagent that runs on its own has a bar in place of the message field", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1440, height: 860, storage: settled });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Toggle right panel]");
  await app.press("role:button[Subagents]");
  await app.press("role:button[Review the public API]");
  await app.waitFor("Completed in 3m");
  await app.press("role:button[Open parent]");
  await app.waitFor("role:header[Refactor the event queue]");
});
