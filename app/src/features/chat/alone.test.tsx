import { expect, open, test } from "nsh/test";

test("a subagent that runs on its own has a bar in place of the message field", async () => {
  const app = await open("./samples/alone.tsx", { platform: "windows", width: 900, height: 600 });
  await app.waitFor("Completed in 3m");
  await app.waitFor("Working 1m");
  // Only the one that is known to have started agents offers their work, only one with a parent leads there.
  expect(app.count("role:button[Subagent work]")).toBe(1);
  expect(app.count("role:button[Open parent]")).toBe(1);
  await app.press("role:button[Open parent]");
  await app.waitFor("Shown: queue");
});
